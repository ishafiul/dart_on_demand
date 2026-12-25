//! One cell (an app's kv binding) on the node that owns it: a redb file,
//! a writer thread and a shipper thread.
//!
//! The writer commits whatever writes are waiting as one transaction with
//! the next txid. The same transaction puts the encoded writes in an outbox
//! table, so a write is never on disk without also being queued for the
//! bucket. The shipper uploads the outbox as log segments, oldest first,
//! deletes what it uploaded, and now and then writes a snapshot and removes
//! the segments it replaces.
//!
//! In `Durability::Bucket` a write returns once its segment is in the
//! bucket; in `Durability::Local`, once it is on this node's disk.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use redb::{Database, ReadableDatabase, ReadableTable, ReadableTableMetadata, TableDefinition};
use store::blob::BlobStore;

use super::log::{encode_ops, LogName, Op, Segment, SnapName};
use super::owner::Lease;
use super::{now_ms, Durability, Entry, KeyInfo, KvError, Page, MAX_LIST};
use nodelog::log::{log, Event};

/// key -> expiry (8 bytes, big-endian, 0 = never) ++ value.
const DATA: TableDefinition<&[u8], &[u8]> = TableDefinition::new("data");
/// expiry ++ key -> ().
const EXPIRY: TableDefinition<&[u8], ()> = TableDefinition::new("expiry");
/// "txid", "epoch", "bytes" (the size of every key and value in DATA).
const META: TableDefinition<&str, u64> = TableDefinition::new("meta");
/// txid -> its writes, encoded, until uploaded.
const OUTBOX: TableDefinition<u64, &[u8]> = TableDefinition::new("outbox");

/// Most writes committed together.
const MAX_BATCH: usize = 1000;
/// Largest log segment the shipper builds from the outbox.
const MAX_SEGMENT: usize = 8 << 20;
/// A snapshot replaces the logs once there are this many since the last…
const SNAP_AFTER_LOGS: u64 = 500;
/// …or this many bytes.
const SNAP_AFTER_BYTES: u64 = 32 << 20;
/// How often the shipper makes the local copy durable.
const SYNC_EVERY: Duration = Duration::from_secs(1);
/// How long a write waits for the bucket in `Durability::Bucket`.
const SHIP_WAIT: Duration = Duration::from_secs(10);

fn err(e: impl std::fmt::Display) -> KvError {
    KvError::internal(format!("kv: {e}"))
}

fn expiry_key(at: u64, key: &[u8]) -> Vec<u8> {
    let mut k = at.to_be_bytes().to_vec();
    k.extend_from_slice(key);
    k
}

fn expires(stored: &[u8]) -> Option<u64> {
    let at = u64::from_be_bytes(stored.get(..8)?.try_into().ok()?);
    (at != 0).then_some(at)
}

fn live(stored: &[u8], now: u64) -> bool {
    expires(stored).is_none_or(|at| at > now)
}

/// The meta key for a month's write count.
fn count_key(month: &str) -> String {
    format!("writes:{month}")
}

/// What a key and its value count for in a store's size.
fn size(key: &[u8], value: usize) -> u64 {
    (key.len() + value) as u64
}

/// What `ops` add, if they replace nothing.
pub fn added(ops: &[Op]) -> u64 {
    let put = |op: &Op| if let Op::Put(k, _, v) = op { size(k, v.len()) } else { 0 };
    ops.iter().map(put).sum()
}

/// Applies writes to the tables (no txid, no outbox: also used to rebuild).
fn apply(
    data: &mut redb::Table<&[u8], &[u8]>,
    exp: &mut redb::Table<&[u8], ()>,
    meta: &mut redb::Table<&str, u64>,
    ops: &[Op],
) -> Result<(), redb::Error> {
    let mut bytes = meta.get("bytes")?.map_or(0, |v| v.value());
    for op in ops {
        let key = match op {
            Op::Count(month, n) => {
                meta.insert(count_key(month).as_str(), *n)?;
                continue;
            }
            Op::Alarm(at) => {
                meta.insert("alarm", *at)?;
                continue;
            }
            Op::Put(k, ..) | Op::Delete(k) => k,
        };
        if let Some(old) = data.remove(key.as_slice())? {
            bytes = bytes.saturating_sub(size(key, old.value().len().saturating_sub(8)));
            if let Some(at) = expires(old.value()) {
                exp.remove(expiry_key(at, key).as_slice())?;
            }
        }
        if let Op::Put(k, at, v) = op {
            let mut stored = Vec::with_capacity(8 + v.len());
            stored.extend_from_slice(&at.to_be_bytes());
            stored.extend_from_slice(v);
            data.insert(k.as_slice(), stored.as_slice())?;
            bytes += size(k, v.len());
            if *at != 0 {
                exp.insert(expiry_key(*at, k).as_slice(), ())?;
            }
        }
    }
    meta.insert("bytes", bytes)?;
    Ok(())
}

/// A local copy's state, from its meta table.
pub struct Local {
    pub txid: u64,
    pub epoch: u64,
    /// Writes not yet in the bucket.
    pub unshipped: u64,
}

pub fn open_db(path: &Path) -> Result<Database, KvError> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| err(format!("{}: {e}", dir.display())))?;
    }
    // A cell that was just closed may still be open in a request finishing
    // on it; that takes moments.
    let mut tries = 0;
    let db = loop {
        match Database::create(path) {
            Ok(db) => break db,
            Err(redb::DatabaseError::DatabaseAlreadyOpen) if tries < 50 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(e) => return Err(err(format!("{}: {e}", path.display()))),
        }
    };
    let w = db.begin_write().map_err(err)?;
    {
        let data = w.open_table(DATA).map_err(err)?;
        let mut meta = w.open_table(META).map_err(err)?;
        // A copy from before sizes were kept: add it up once.
        if meta.get("bytes").map_err(err)?.is_none() {
            let mut bytes = 0;
            for item in data.iter().map_err(err)? {
                let (k, v) = item.map_err(err)?;
                bytes += size(k.value(), v.value().len().saturating_sub(8));
            }
            meta.insert("bytes", bytes).map_err(err)?;
        }
    }
    w.open_table(EXPIRY).map_err(err)?;
    w.open_table(OUTBOX).map_err(err)?;
    w.commit().map_err(err)?;
    Ok(db)
}

pub fn local_state(db: &Database) -> Result<Local, KvError> {
    let r = db.begin_read().map_err(err)?;
    let m = r.open_table(META).map_err(err)?;
    let get = |k| m.get(k).map(|v| v.map_or(0, |v| v.value()));
    Ok(Local {
        txid: get("txid").map_err(err)?,
        epoch: get("epoch").map_err(err)?,
        unshipped: r.open_table(OUTBOX).map_err(err)?.len().map_err(err)?,
    })
}

/// Writes a cell took in `month` (0 if unreadable).
pub fn month_writes(db: &Database, month: &str) -> u64 {
    let read = || -> Result<u64, redb::Error> {
        let r = db.begin_read()?;
        let m = r.open_table(META)?;
        let n = m.get(count_key(month).as_str())?.map_or(0, |v| v.value());
        Ok(n)
    };
    read().unwrap_or(0)
}

/// The size of a cell's keys and values (0 if unreadable).
pub fn stored_bytes(db: &Database) -> u64 {
    let read = || -> Result<u64, redb::Error> {
        let r = db.begin_read()?;
        let n = r.open_table(META)?.get("bytes")?.map_or(0, |v| v.value());
        Ok(n)
    };
    read().unwrap_or(0)
}

/// Replays `segments` (a snapshot first, if any) into the cell: from empty
/// if `fresh`, else on top of what's there. Sets its txid and epoch and
/// empties the outbox.
pub fn rebuild(db: &Database, fresh: bool, segments: &[Segment], txid: u64, epoch: u64) -> Result<(), KvError> {
    let mut w = db.begin_write().map_err(err)?;
    w.set_durability(redb::Durability::Immediate).map_err(err)?;
    if fresh {
        w.delete_table(DATA).map_err(err)?;
        w.delete_table(EXPIRY).map_err(err)?;
    }
    w.delete_table(OUTBOX).map_err(err)?;
    {
        let mut d = w.open_table(DATA).map_err(err)?;
        let mut e = w.open_table(EXPIRY).map_err(err)?;
        let mut m = w.open_table(META).map_err(err)?;
        if fresh {
            m.insert("bytes", 0).map_err(err)?;
        }
        for seg in segments {
            apply(&mut d, &mut e, &mut m, &seg.ops).map_err(err)?;
        }
        m.insert("txid", txid).map_err(err)?;
        m.insert("epoch", epoch).map_err(err)?;
        w.open_table(OUTBOX).map_err(err)?;
    }
    w.commit().map_err(err)
}

/// Uploads the oldest writes in the outbox (up to MAX_SEGMENT) as one log
/// segment of `epoch`, then removes them from the outbox. Ok(Some((last
/// txid, segment size))), or Ok(None) if the outbox is empty.
///
/// Removing them needn't reach the disk (`durable` false): after a crash
/// they're sent again, and segments may overlap.
pub fn ship_once(db: &Database, store: &dyn BlobStore, prefix: &str, epoch: u64, durable: bool) -> Result<Option<(u64, usize)>, String> {
    let (first, last, body) = {
        let r = db.begin_read().map_err(|e| e.to_string())?;
        let t = r.open_table(OUTBOX).map_err(|e| e.to_string())?;
        let mut body = Vec::new();
        let (mut first, mut last) = (None, 0);
        for item in t.iter().map_err(|e| e.to_string())? {
            let (k, v) = item.map_err(|e| e.to_string())?;
            if first.is_some() && body.len() + v.value().len() > MAX_SEGMENT {
                break;
            }
            first.get_or_insert(k.value());
            last = k.value();
            body.extend_from_slice(v.value());
        }
        match first {
            Some(f) => (f, last, body),
            None => return Ok(None),
        }
    };
    let seg = Segment::encode(false, epoch, first, last, &body);
    store.put(&LogName { first, last, epoch }.key(prefix), &seg)?;
    let mut w = db.begin_write().map_err(|e| e.to_string())?;
    if !durable {
        w.set_durability(redb::Durability::None).map_err(|e| e.to_string())?;
    }
    {
        let mut t = w.open_table(OUTBOX).map_err(|e| e.to_string())?;
        for txid in first..=last {
            t.remove(txid).map_err(|e| e.to_string())?;
        }
    }
    w.commit().map_err(|e| e.to_string())?;
    Ok(Some((last, seg.len())))
}

/// A key and its value.
pub type Pair = (Vec<u8>, Vec<u8>);

type Reply = mpsc::SyncSender<Result<(), KvError>>;

enum Job {
    /// Writes committed together (one request's, or one object turn's), and
    /// whether a full store refuses them.
    Write(Vec<Op>, bool, Reply),
    Stop,
}

/// What the writer, the shipper and readers share.
struct Shared {
    db: Database,
    store: Arc<dyn BlobStore>,
    lease: Arc<Lease>,
    /// `kv/cells/<app>/<BINDING>/`.
    prefix: String,
    name: String,
    epoch: u64,
    durability: Durability,
    /// Most bytes it may hold.
    max: Option<u64>,
    /// How many it holds, as in the meta table.
    bytes: AtomicU64,
    /// Writes waiting for their txid to reach the bucket.
    waiting: Mutex<VecDeque<(u64, Instant, Reply)>>,
    /// Wakes the shipper.
    wake: Condvar,
    pending: Mutex<bool>,
    stopping: AtomicBool,
    /// The last commit that reached the disk.
    synced: Mutex<Instant>,
    /// Logs and bytes shipped since the last snapshot.
    logs_since_snap: AtomicU64,
    bytes_since_snap: AtomicU64,
}

pub struct Cell {
    shared: Arc<Shared>,
    jobs: mpsc::Sender<Job>,
    threads: Mutex<Vec<JoinHandle<()>>>,
    pub last_used: AtomicU64,
    pub path: PathBuf,
    pins: std::sync::atomic::AtomicUsize,
}

pub struct Opened {
    pub db: Database,
    pub path: PathBuf,
    pub prefix: String,
    pub name: String,
    pub epoch: u64,
    /// Logs since the snapshot the cell was rebuilt from, if known.
    pub logs_since_snap: u64,
    /// Most bytes it may hold (see [`Cell::write_limited`]).
    pub max: Option<u64>,
}

impl Cell {
    pub fn start(o: Opened, store: Arc<dyn BlobStore>, lease: Arc<Lease>, durability: Durability) -> Arc<Cell> {
        let bytes = AtomicU64::new(stored_bytes(&o.db));
        let shared = Arc::new(Shared {
            max: o.max,
            bytes,
            db: o.db,
            store,
            lease,
            prefix: o.prefix,
            name: o.name,
            epoch: o.epoch,
            durability,
            waiting: Mutex::new(VecDeque::new()),
            wake: Condvar::new(),
            pending: Mutex::new(true),
            stopping: AtomicBool::new(false),
            synced: Mutex::new(Instant::now()),
            logs_since_snap: AtomicU64::new(o.logs_since_snap),
            bytes_since_snap: AtomicU64::new(0),
        });
        let (jobs, rx) = mpsc::channel();
        let w = shared.clone();
        let s = shared.clone();
        let threads = vec![
            std::thread::Builder::new().name("kv-writer".into()).spawn(move || write_loop(&w, rx)).expect("spawn kv-writer"),
            std::thread::Builder::new().name("kv-shipper".into()).spawn(move || ship_loop(s)).expect("spawn kv-shipper"),
        ];
        Arc::new(Cell { shared, jobs, threads: Mutex::new(threads), last_used: AtomicU64::new(now_ms()), path: o.path, pins: Default::default() })
    }

    pub fn epoch(&self) -> u64 {
        self.shared.epoch
    }

    fn touch(&self) -> Result<(), KvError> {
        self.last_used.store(now_ms(), Ordering::Relaxed);
        if self.shared.stopping.load(Ordering::SeqCst) {
            return Err(KvError::moved());
        }
        if !self.shared.lease.valid() {
            return Err(KvError::unavailable(self.shared.lease.unavailable()));
        }
        Ok(())
    }

    /// Writes that land together or not at all: one transaction. For the
    /// node's own bookkeeping: a full store takes them too.
    pub fn write_all(&self, ops: Vec<Op>) -> Result<(), KvError> {
        self.send(ops, false)
    }

    /// Like [`Cell::write_all`], for what an app stores: refused (507) if it
    /// would make the store larger than its limit.
    pub fn write_limited(&self, ops: Vec<Op>) -> Result<(), KvError> {
        self.send(ops, true)
    }

    /// The size of every key and value here.
    pub fn bytes(&self) -> u64 {
        self.shared.bytes.load(Ordering::Relaxed)
    }

    /// How much larger `ops` make it, counting what they replace.
    pub fn growth(&self, ops: &[Op]) -> Result<i64, KvError> {
        self.shared.growth(ops)
    }

    fn send(&self, ops: Vec<Op>, limited: bool) -> Result<(), KvError> {
        self.touch()?;
        if ops.is_empty() {
            return Ok(());
        }
        let (tx, rx) = mpsc::sync_channel(1);
        self.jobs.send(Job::Write(ops, limited, tx)).map_err(|_| KvError::moved())?;
        rx.recv().map_err(|_| KvError::moved())?
    }

    /// Counts as a use, so an idle cell isn't let go while it's busy.
    pub fn mark_used(&self) {
        self.last_used.store(now_ms(), Ordering::Relaxed);
    }

    /// Keeps the cell here while something depends on this node having it
    /// (a durable object's open WebSockets): it isn't let go when idle.
    pub fn pin(&self) {
        self.pins.fetch_add(1, Ordering::SeqCst);
    }

    pub fn unpin(&self) {
        let _ = self.pins.try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1));
    }

    /// Closed (let go, moved, or the node fenced itself).
    pub fn is_closed(&self) -> bool {
        self.shared.stopping.load(Ordering::SeqCst)
    }

    pub fn pinned(&self) -> bool {
        self.pins.load(Ordering::SeqCst) > 0
    }

    /// The durable object's alarm, ms since the epoch.
    pub fn alarm(&self) -> Option<u64> {
        let read = || -> Result<u64, redb::Error> {
            let r = self.shared.db.begin_read()?;
            let m = r.open_table(META)?;
            let at = m.get("alarm")?.map_or(0, |v| v.value());
            Ok(at)
        };
        read().ok().filter(|at| *at != 0)
    }

    /// Every live key and value (for loading a durable object).
    pub fn all(&self) -> Result<Vec<Pair>, KvError> {
        self.touch()?;
        let r = self.shared.db.begin_read().map_err(err)?;
        let t = r.open_table(DATA).map_err(err)?;
        let now = now_ms();
        let mut out = Vec::new();
        for item in t.iter().map_err(err)? {
            let (k, v) = item.map_err(err)?;
            if live(v.value(), now) {
                out.push((k.value().to_vec(), v.value()[8..].to_vec()));
            }
        }
        Ok(out)
    }

    /// Live keys under `prefix`, in order, until `each` says false.
    pub fn scan(&self, prefix: &[u8], mut each: impl FnMut(&[u8], &[u8]) -> bool) -> Result<(), KvError> {
        self.touch()?;
        let r = self.shared.db.begin_read().map_err(err)?;
        let t = r.open_table(DATA).map_err(err)?;
        let now = now_ms();
        for item in t.range(prefix..).map_err(err)? {
            let (k, v) = item.map_err(err)?;
            let (k, v) = (k.value(), v.value());
            if !k.starts_with(prefix) || (live(v, now) && !each(k, &v[8..])) {
                break;
            }
        }
        Ok(())
    }

    pub fn get(&self, key: &[u8]) -> Result<Option<Entry>, KvError> {
        self.touch()?;
        let r = self.shared.db.begin_read().map_err(err)?;
        let t = r.open_table(DATA).map_err(err)?;
        let Some(v) = t.get(key).map_err(err)? else { return Ok(None) };
        let stored = v.value();
        if !live(stored, now_ms()) {
            return Ok(None);
        }
        Ok(Some(Entry { value: stored[8..].to_vec(), expires_at: expires(stored) }))
    }

    pub fn list(&self, prefix: &str, cursor: Option<&str>, limit: usize) -> Result<Page, KvError> {
        self.touch()?;
        let limit = limit.clamp(1, MAX_LIST);
        let r = self.shared.db.begin_read().map_err(err)?;
        let t = r.open_table(DATA).map_err(err)?;
        let start = match cursor {
            Some(c) if c.as_bytes() > prefix.as_bytes() => {
                let mut s = c.as_bytes().to_vec();
                s.push(0);
                s
            }
            _ => prefix.as_bytes().to_vec(),
        };
        let now = now_ms();
        let mut keys = Vec::new();
        for item in t.range(start.as_slice()..).map_err(err)? {
            let (k, v) = item.map_err(err)?;
            let k = k.value();
            if !k.starts_with(prefix.as_bytes()) {
                break;
            }
            if !live(v.value(), now) {
                continue;
            }
            if keys.len() == limit {
                let cursor = keys.last().map(|k: &KeyInfo| k.name.clone());
                return Ok(Page { keys, cursor });
            }
            keys.push(KeyInfo { name: String::from_utf8_lossy(k).into_owned(), expires_at: expires(v.value()) });
        }
        Ok(Page { keys, cursor: None })
    }

    /// Writes this cell took in `month`.
    pub fn writes(&self, month: &str) -> u64 {
        month_writes(&self.shared.db, month)
    }

    /// Removes expired keys, up to `max`. Local only: expiry is in the data,
    /// so every copy agrees without logging it.
    pub fn sweep(&self, max: usize) -> Result<usize, KvError> {
        let now = now_ms();
        let w = self.shared.db.begin_write().map_err(err)?;
        let mut n = 0;
        {
            let mut exp = w.open_table(EXPIRY).map_err(err)?;
            let mut data = w.open_table(DATA).map_err(err)?;
            let mut meta = w.open_table(META).map_err(err)?;
            let mut bytes = meta.get("bytes").map_err(err)?.map_or(0, |v| v.value());
            let due: Vec<Vec<u8>> = exp
                .range(..now.to_be_bytes().as_slice())
                .map_err(err)?
                .take(max)
                .filter_map(|e| e.ok().map(|(k, _)| k.value().to_vec()))
                .collect();
            for ek in due {
                exp.remove(ek.as_slice()).map_err(err)?;
                if let Some(old) = data.remove(&ek[8..]).map_err(err)? {
                    bytes = bytes.saturating_sub(size(&ek[8..], old.value().len().saturating_sub(8)));
                }
                n += 1;
            }
            meta.insert("bytes", bytes).map_err(err)?;
            // Writers take turns, so this can't undo a later one's.
            self.shared.bytes.store(bytes, Ordering::Relaxed);
        }
        w.commit().map_err(err)?;
        Ok(n)
    }

    /// Stops the threads once every write is in the bucket (or `deadline`
    /// passes). Ok(true) if nothing is left unshipped.
    pub fn close(&self, deadline: Duration) -> bool {
        let _ = self.jobs.send(Job::Stop);
        let until = Instant::now() + deadline;
        let mut shipped = false;
        while Instant::now() < until {
            match local_state(&self.shared.db) {
                Ok(l) if l.unshipped == 0 => {
                    shipped = true;
                    break;
                }
                _ => {
                    self.shared.kick();
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
        }
        self.shared.stopping.store(true, Ordering::SeqCst);
        self.shared.kick();
        for t in self.threads.lock().unwrap().drain(..) {
            let _ = t.join();
        }
        // Everything so far onto the disk.
        if let Ok(w) = self.shared.db.begin_write() {
            let _ = w.commit();
        }
        shipped
    }
}

impl Shared {
    fn growth(&self, ops: &[Op]) -> Result<i64, KvError> {
        let r = self.db.begin_read().map_err(err)?;
        let t = r.open_table(DATA).map_err(err)?;
        // The last op on a key is what stays.
        let mut last = std::collections::HashMap::new();
        for op in ops {
            match op {
                Op::Put(k, _, v) => last.insert(k.as_slice(), size(k, v.len()) as i64),
                Op::Delete(k) => last.insert(k.as_slice(), 0),
                Op::Count(..) | Op::Alarm(_) => None,
            };
        }
        let mut n = 0;
        for (k, new) in last {
            let old = t.get(k).map_err(err)?.map_or(0, |v| size(k, v.value().len().saturating_sub(8)));
            n += new - old as i64;
        }
        Ok(n)
    }

    /// Refuses writes that would make the store too big. `used`: its size
    /// with the writes already let in with them.
    fn fits(&self, ops: &[Op], used: &mut u64) -> Result<(), KvError> {
        let Some(max) = self.max else { return Ok(()) };
        let mut more = added(ops);
        if more > 0 && *used + more > max {
            let growth = self.growth(ops)?;
            if growth > 0 && *used + growth as u64 > max {
                return Err(KvError::full(format!(
                    "this store has {used} of the {max} bytes it can hold. Delete keys to make room; reads and deletes still work."
                )));
            }
            more = growth.max(0) as u64;
        }
        *used += more;
        Ok(())
    }

    fn kick(&self) {
        *self.pending.lock().unwrap() = true;
        self.wake.notify_one();
    }

    /// One transaction for a batch: the writes, the month's new write
    /// count, the next txid, the outbox.
    fn commit(&self, ops: &[Op]) -> Result<u64, KvError> {
        let mut w = self.db.begin_write().map_err(err)?;
        if self.durability == Durability::Bucket {
            // The bucket is what makes it durable. If this commit is lost in
            // a crash, the cell catches up from the bucket when reopened.
            w.set_durability(redb::Durability::None).map_err(err)?;
        }
        let txid;
        {
            let mut meta = w.open_table(META).map_err(err)?;
            txid = meta.get("txid").map_err(err)?.map_or(0, |v| v.value()) + 1;
            meta.insert("txid", txid).map_err(err)?;
            let month = super::month(now_ms());
            let count = meta.get(count_key(&month).as_str()).map_err(err)?.map_or(0, |v| v.value()) + ops.len() as u64;
            let mut ops = ops.to_vec();
            ops.push(Op::Count(month, count));
            let mut data = w.open_table(DATA).map_err(err)?;
            let mut exp = w.open_table(EXPIRY).map_err(err)?;
            apply(&mut data, &mut exp, &mut meta, &ops).map_err(err)?;
            self.bytes.store(meta.get("bytes").map_err(err)?.map_or(0, |v| v.value()), Ordering::Relaxed);
            let mut enc = Vec::new();
            encode_ops(&ops, &mut enc);
            w.open_table(OUTBOX).map_err(err)?.insert(txid, enc.as_slice()).map_err(err)?;
        }
        w.commit().map_err(err)?;
        Ok(txid)
    }

    fn ship(&self) -> Result<Option<u64>, String> {
        // Reach the disk now and then, so a restart has less to catch up on.
        let durable = self.synced.lock().unwrap().elapsed() > SYNC_EVERY;
        let Some((last, bytes)) = ship_once(&self.db, &*self.store, &self.prefix, self.epoch, durable)? else { return Ok(None) };
        if durable {
            *self.synced.lock().unwrap() = Instant::now();
        }
        self.logs_since_snap.fetch_add(1, Ordering::Relaxed);
        self.bytes_since_snap.fetch_add(bytes as u64, Ordering::Relaxed);
        Ok(Some(last))
    }

    /// Answers the writes that waited for txids up to `shipped`, and fails
    /// those that waited too long.
    fn answer(&self, shipped: Option<u64>, error: Option<&str>) {
        let mut w = self.waiting.lock().unwrap();
        let now = Instant::now();
        w.retain(|(txid, since, reply)| {
            if shipped.is_some_and(|s| *txid <= s) {
                let _ = reply.try_send(Ok(()));
                false
            } else if let Some(e) = error.filter(|_| now.duration_since(*since) > SHIP_WAIT) {
                let _ = reply.try_send(Err(KvError::unavailable(format!(
                    "the write is saved on this node but not yet in the bucket, and will be retried: {e}"
                ))));
                false
            } else {
                true
            }
        });
    }

    /// Writes a snapshot at the current txid and deletes the logs (and
    /// older snapshots) it replaces.
    fn snapshot(&self) -> Result<(), String> {
        // Counted from here on; put back if this one fails.
        let logs = self.logs_since_snap.swap(0, Ordering::Relaxed);
        let bytes = self.bytes_since_snap.swap(0, Ordering::Relaxed);
        let r = self.write_snapshot();
        if r.is_err() {
            self.logs_since_snap.fetch_add(logs, Ordering::Relaxed);
            self.bytes_since_snap.fetch_add(bytes, Ordering::Relaxed);
        }
        r
    }

    fn write_snapshot(&self) -> Result<(), String> {
        // It holds the whole store in memory, so one at a time on this node.
        static ONE: Mutex<()> = Mutex::new(());
        let one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let (txid, seg) = {
            let r = self.db.begin_read().map_err(|e| e.to_string())?;
            let meta = r.open_table(META).map_err(|e| e.to_string())?;
            let txid = meta.get("txid").map_err(|e| e.to_string())?.map_or(0, |v| v.value());
            let t = r.open_table(DATA).map_err(|e| e.to_string())?;
            let now = now_ms();
            let mut seg = Vec::with_capacity(self.bytes.load(Ordering::Relaxed) as usize + 1024);
            Segment::begin(true, self.epoch, 0, txid, &mut seg);
            // This month's count and the alarm travel in the snapshot too.
            let month = super::month(now);
            if let Some(n) = meta.get(count_key(&month).as_str()).map_err(|e| e.to_string())? {
                encode_ops(&[Op::Count(month, n.value())], &mut seg);
            }
            if let Some(at) = meta.get("alarm").map_err(|e| e.to_string())?.filter(|a| a.value() != 0) {
                encode_ops(&[Op::Alarm(at.value())], &mut seg);
            }
            for item in t.iter().map_err(|e| e.to_string())? {
                let (k, v) = item.map_err(|e| e.to_string())?;
                if live(v.value(), now) {
                    let put = Op::Put(k.value().to_vec(), expires(v.value()).unwrap_or(0), v.value()[8..].to_vec());
                    encode_ops(&[put], &mut seg);
                }
            }
            Segment::end(&mut seg);
            (txid, seg)
        };
        let snap = SnapName { txid, epoch: self.epoch };
        self.store.put(&snap.key(&self.prefix), &seg)?;
        drop(seg);
        drop(one);
        // Only an owner that is surely still the owner deletes anything.
        if !self.lease.valid() {
            return Ok(());
        }
        let mut gone: Vec<String> = Vec::new();
        for name in self.store.children(&format!("{}log/", self.prefix))? {
            if LogName::parse(&name).is_some_and(|l| l.last <= txid) {
                gone.push(format!("{}log/{name}", self.prefix));
            }
        }
        for name in self.store.children(&format!("{}snap/", self.prefix))? {
            if SnapName::parse(&name).is_some_and(|s| s.txid < txid) {
                gone.push(format!("{}snap/{name}", self.prefix));
            }
        }
        self.store.delete_many(&gone)?;
        Ok(())
    }
}

fn write_loop(s: &Shared, jobs: mpsc::Receiver<Job>) {
    while let Ok(first) = jobs.recv() {
        let mut batch = Vec::new();
        let mut stop = false;
        let mut used = s.bytes.load(Ordering::Relaxed);
        for job in std::iter::once(first).chain(std::iter::from_fn(|| jobs.try_recv().ok())).take(MAX_BATCH) {
            match job {
                Job::Write(ops, limited, reply) => match if limited { s.fits(&ops, &mut used) } else { Ok(()) } {
                    Ok(()) => batch.push((ops, reply)),
                    Err(e) => {
                        let _ = reply.send(Err(e));
                    }
                },
                Job::Stop => stop = true,
            }
        }
        if !batch.is_empty() {
            // Held through the commit: the shipper may upload this txid the
            // moment it's committed, and its answer() must find these
            // replies waiting. Taken after the commit, an upload in between
            // answers before they're there, and nothing answers them later.
            let mut waiting = (s.durability == Durability::Bucket).then(|| s.waiting.lock().unwrap());
            let result = if s.lease.valid() {
                let ops: Vec<Op> = batch.iter().flat_map(|(ops, _)| ops.iter().cloned()).collect();
                s.commit(&ops)
            } else {
                Err(KvError::unavailable(s.lease.unavailable()))
            };
            match (result, s.durability) {
                (Ok(txid), Durability::Bucket) => {
                    let now = Instant::now();
                    waiting.take().expect("held for bucket durability").extend(batch.into_iter().map(|(_, r)| (txid, now, r)));
                }
                (Ok(_), Durability::Local) => {
                    for (_, r) in batch {
                        let _ = r.send(Ok(()));
                    }
                }
                (Err(e), _) => {
                    drop(waiting.take());
                    for (_, r) in batch {
                        let _ = r.send(Err(e.clone()));
                    }
                }
            }
            drop(waiting);
            s.kick();
        }
        if stop {
            break;
        }
    }
    // Anything sent after Stop: the caller retries on the new owner.
    while let Ok(Job::Write(_, _, r)) = jobs.try_recv() {
        let _ = r.send(Err(KvError::moved()));
    }
}

fn ship_loop(s: Arc<Shared>) {
    let mut compacting: Option<JoinHandle<()>> = None;
    let mut backoff = Duration::from_millis(100);
    loop {
        {
            // Woken by a write, or every second to see if a snapshot is due.
            let mut p = s.pending.lock().unwrap();
            if !*p {
                p = s.wake.wait_timeout(p, Duration::from_secs(1)).unwrap().0;
            }
            *p = false;
        }
        loop {
            match s.ship() {
                Ok(Some(last)) => {
                    backoff = Duration::from_millis(100);
                    s.answer(Some(last), None);
                }
                Ok(None) => break,
                Err(e) => {
                    s.answer(None, Some(&e));
                    if s.stopping.load(Ordering::SeqCst) {
                        break;
                    }
                    log(Event::Warn, &s.name, format!("kv: cannot upload writes, retrying in {:.1}s: {e}", backoff.as_secs_f64()));
                    std::thread::sleep(backoff);
                    backoff = (backoff * 2).min(Duration::from_secs(5));
                }
            }
        }
        let due = s.logs_since_snap.load(Ordering::Relaxed) >= SNAP_AFTER_LOGS
            || s.bytes_since_snap.load(Ordering::Relaxed) >= SNAP_AFTER_BYTES;
        // Snapshots and the deletes after them take a while: off this
        // thread, so writes keep shipping.
        if due && compacting.as_ref().is_none_or(|t| t.is_finished()) && !s.stopping.load(Ordering::SeqCst) {
            let c = s.clone();
            compacting = std::thread::Builder::new()
                .name("kv-compact".into())
                .spawn(move || {
                    if let Err(e) = c.snapshot() {
                        log(Event::Warn, &c.name, format!("kv: snapshot: {e}"));
                    }
                })
                .ok();
        }
        if s.stopping.load(Ordering::SeqCst) {
            if let Some(t) = compacting.take() {
                let _ = t.join();
            }
            // Whatever is still waiting gets an answer.
            s.answer(None, Some("this node let the cell go"));
            for (_, _, r) in s.waiting.lock().unwrap().drain(..) {
                let _ = r.try_send(Err(KvError::unavailable("the write is saved on this node but not yet in the bucket")));
            }
            return;
        }
    }
}
