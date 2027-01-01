//! Key-value storage for apps' `[[kv]]` bindings, kept in the bucket and
//! served by whichever node owns each one.
//!
//! Each binding of each app is a **cell**: a redb file on the node that owns
//! it, which answers every read and write for it (so reads are never stale).
//! Every commit is also shipped to the bucket as a log segment (see
//! `log.rs`), so any node can rebuild the cell from there. Nodes agree on
//! owners through conditional writes in the bucket (see `owner.rs`), with no
//! other coordination:
//!
//! - A request on a node that doesn't own the cell is forwarded to the one
//!   that does (`peer.rs`).
//! - If the owner's lease has run out (it crashed, or lost the bucket), the
//!   next node that needs the cell takes it over: it rebuilds it from the
//!   bucket and claims it with the next epoch.
//! - A cell nobody used for a while is let go (its writes are all in the
//!   bucket), so it moves to whichever node next needs it, which is usually
//!   where its app now runs.

pub mod cell;
/// The format of a cell in the bucket, shared with the deploy service.
pub use store::kv as log;
pub mod owner;
pub mod peer;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use store::blob::BlobStore;

use crate::link::Link;
use nodelog::log::{log as say, Event};
use cell::{Cell, Opened};
use log::{plan, valid_snap, LogName, Op, Segment, SnapName};
use owner::{Lease, Owner};

/// Longest key, in bytes.
pub const MAX_KEY: usize = 512;
/// Largest value, in bytes.
pub const MAX_VALUE: usize = 1 << 20;
/// Most keys in one list page.
pub const MAX_LIST: usize = 1000;
/// Shortest expiry.
pub const MIN_TTL: Duration = Duration::from_secs(1);
/// Longest time to live taken: 100 years.
pub const MAX_TTL: Duration = Duration::from_secs(100 * 365 * 24 * 3600);

pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// The UTC year and month of `ms`.
fn year_month(ms: u64) -> (i64, u32) {
    // Days to a civil date (Howard Hinnant's algorithm).
    let z = (ms / 86_400_000) as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m)
}

/// `2026-11`: the month writes are counted in (UTC).
pub fn month(ms: u64) -> String {
    let (y, m) = year_month(ms);
    format!("{y}-{m:02}")
}

/// `2026-12-01`: when the count starts again.
fn next_month(ms: u64) -> String {
    let (y, m) = year_month(ms);
    if m == 12 { format!("{}-01-01", y + 1) } else { format!("{y}-{:02}-01", m + 1) }
}

/// When a write counts as done.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Durability {
    /// Once it is in the bucket: no acknowledged write is lost if the node
    /// dies. Writes take a bucket round trip (many share one).
    Bucket,
    /// Once it is on this node's disk; it reaches the bucket moments later.
    /// Faster, but a node that dies with its disk loses its last writes.
    Local,
}

pub struct KvConfig {
    /// Where cells live on this node.
    pub dir: PathBuf,
    pub node: String,
    /// Where other nodes reach this one, if they can.
    pub addr: Option<String>,
    /// How this node reaches the others.
    pub link: Arc<Link>,
    pub durability: Durability,
    /// Let a cell go after this long unused.
    pub release_after: Duration,
    /// Most writes (puts and deletes) an app may make in a calendar month,
    /// over all its bindings. None: no limit.
    pub write_limit: Option<u64>,
    /// Most bytes of keys and values one store (or object, or queue) may
    /// hold. A node has a whole store in memory when it snapshots or
    /// rebuilds it. None: no limit.
    pub store_limit: Option<u64>,
    /// Most bytes an app may hold in all of them. None: no limit.
    pub app_limit: Option<u64>,
}

/// A refused request, with its HTTP status.
#[derive(Debug, Clone, PartialEq)]
pub struct KvError {
    pub status: u16,
    pub msg: String,
}

impl std::fmt::Display for KvError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{} {}", self.status, self.msg)
    }
}

/// Status for "ask again": the cell moved while the request was on its way.
pub const MOVED: u16 = 421;

impl KvError {
    pub fn bad(msg: impl Into<String>) -> KvError {
        KvError { status: 400, msg: msg.into() }
    }
    pub fn internal(msg: impl Into<String>) -> KvError {
        KvError { status: 500, msg: msg.into() }
    }
    pub fn unavailable(msg: impl Into<String>) -> KvError {
        KvError { status: 503, msg: msg.into() }
    }
    pub fn limited(msg: impl Into<String>) -> KvError {
        KvError { status: 429, msg: msg.into() }
    }
    pub fn full(msg: impl Into<String>) -> KvError {
        KvError { status: 507, msg: msg.into() }
    }
    pub fn moved() -> KvError {
        KvError { status: MOVED, msg: "this node no longer has the cell".into() }
    }
}

/// A stored value.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub value: Vec<u8>,
    /// ms since the epoch.
    pub expires_at: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct KeyInfo {
    pub name: String,
    pub expires_at: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Page {
    pub keys: Vec<KeyInfo>,
    pub cursor: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Get(String),
    Put(String, Vec<u8>, Option<Duration>),
    Delete(String),
    List { prefix: String, cursor: Option<String>, limit: usize },
}

#[derive(Debug, PartialEq)]
pub enum Outcome {
    Value(Option<Entry>),
    Done,
    Page(Page),
}

pub fn check_key(key: &str) -> Result<(), KvError> {
    match key.len() {
        0 => Err(KvError::bad("empty key")),
        n if n > MAX_KEY => Err(KvError::bad(format!("key is {n} bytes, over the {MAX_KEY} byte limit"))),
        _ => Ok(()),
    }
}

impl Action {
    fn check(&self) -> Result<(), KvError> {
        match self {
            Action::Get(k) | Action::Delete(k) => check_key(k),
            Action::Put(k, v, _) => {
                check_key(k)?;
                if v.len() > MAX_VALUE {
                    return Err(KvError { status: 413, msg: format!("value is {} bytes, over the {MAX_VALUE} byte limit", v.len()) });
                }
                Ok(())
            }
            Action::List { .. } => Ok(()),
        }
    }
}

/// Where a cell is served.
pub enum Place {
    Here(Arc<Cell>),
    /// Another node, at this address.
    There(String),
}

enum State {
    Closed,
    Open(Arc<Cell>),
    /// Owned by a live node elsewhere, as of `checked` (ms).
    Elsewhere { addr: String, checked: u64 },
}

/// One cell's state here. Its lock is held while claiming, so a cell is
/// claimed once however many requests arrive together.
struct Slot {
    app: String,
    binding: String,
    state: Mutex<State>,
}

/// How many cells close at once when the node stops, and how long they may
/// take together to get their last writes to the bucket.
const CLOSE_AT_ONCE: usize = 16;
const CLOSE_ALL: Duration = Duration::from_secs(10);

/// How long to trust that a cell is on another node before asking the
/// bucket again.
const ELSEWHERE_FOR: u64 = 2_000;

pub struct Kv {
    cfg: KvConfig,
    store: Arc<dyn BlobStore>,
    pub lease: Arc<Lease>,
    slots: Mutex<HashMap<(String, String), Arc<Slot>>>,
    /// Cells not open here, by (app, binding), as last seen.
    counts: Mutex<HashMap<(String, String), Seen>>,
    /// Apps whose cell files here were all read into `counts`.
    counted_files: Mutex<HashSet<String>>,
    /// Each app's bindings, from its settings, for counting its writes.
    declared: Mutex<HashMap<String, Vec<String>>>,
    /// Apps whose team is over a quota, as the deploy service last said:
    /// those that can store no more, and those that can't write this month.
    held: RwLock<(HashSet<String>, HashSet<String>)>,
}

/// What a closed cell had when it was last open here.
#[derive(Clone, Default)]
struct Seen {
    month: String,
    /// Its writes in `month`.
    writes: u64,
    bytes: u64,
}

/// A cell the node keeps for itself (a `[[cron]]` job's), whose writes aren't
/// the app's.
fn node_own(cell: &str) -> bool {
    cell.split_once('.').is_some_and(|(binding, _)| log::reserved(binding))
}

fn cell_prefix(app: &str, binding: &str) -> String {
    format!("kv/cells/{app}/{binding}/")
}

impl Kv {
    /// Starts this node's lease (waiting for the bucket once, briefly) and
    /// the background upkeep.
    pub fn open(cfg: KvConfig, store: Arc<dyn BlobStore>) -> Result<Arc<Kv>, String> {
        std::fs::create_dir_all(&cfg.dir).map_err(|e| format!("{}: {e}", cfg.dir.display()))?;
        let lease = Lease::new(cfg.node.clone(), cfg.addr.clone(), store.clone());
        if let Err(e) = lease.renew() {
            say(Event::Warn, "-", format!("kv: cannot reach the bucket yet, kv waits for it: {e}"));
        }
        lease.keep();
        let kv = Arc::new(Kv { cfg, store, lease, slots: Mutex::new(HashMap::new()),
            counts: Mutex::new(HashMap::new()),
            counted_files: Mutex::new(HashSet::new()),
            declared: Mutex::new(HashMap::new()),
            held: RwLock::default(),
        });
        let k = kv.clone();
        std::thread::Builder::new().name("kv-upkeep".into()).spawn(move || k.upkeep()).map_err(|e| e.to_string())?;
        Ok(kv)
    }

    pub fn node(&self) -> &str {
        &self.cfg.node
    }

    /// Where other nodes reach this one, if they can.
    pub fn addr(&self) -> Option<&str> {
        self.cfg.addr.as_deref()
    }

    /// How this node reaches the others.
    pub fn link(&self) -> &Arc<Link> {
        &self.cfg.link
    }

    /// An admin removed this node: it lets go of everything it has, and
    /// serves no data until it starts again. Blocks.
    pub fn leave(&self) {
        self.close_all();
        self.lease.stop();
    }

    /// The bucket (for durable objects' wake entries).
    pub fn store(&self) -> &Arc<dyn BlobStore> {
        &self.store
    }

    /// The cell if it is open here.
    pub fn open_cell(&self, app: &str, cell: &str) -> Option<Arc<Cell>> {
        let slot = self.slots.lock().unwrap().get(&(app.to_string(), cell.to_string())).cloned()?;
        let st = slot.state.lock().unwrap();
        match &*st {
            State::Open(c) => Some(c.clone()),
            _ => None,
        }
    }

    fn slot(&self, app: &str, binding: &str) -> Arc<Slot> {
        self.slots
            .lock()
            .unwrap()
            .entry((app.to_string(), binding.to_string()))
            .or_insert_with(|| {
                Arc::new(Slot { app: app.to_string(), binding: binding.to_string(), state: Mutex::new(State::Closed) })
            })
            .clone()
    }

    /// Runs one request for `app`'s `binding`, here or on the owner.
    /// `forwarded`: it came from another node, so it is answered here or
    /// not at all.
    pub fn call(&self, app: &str, binding: &str, action: Action, forwarded: bool) -> Result<Outcome, KvError> {
        action.check()?;
        let slot = self.slot(app, binding);
        let mut last = KvError::moved();
        for _ in 0..3 {
            let r = match self.locate(&slot, forwarded)? {
                Place::Here(cell) => {
                    if matches!(action, Action::Put(..) | Action::Delete(_)) {
                        self.check_limit(app, 1)?;
                    }
                    self.run(app, &cell, action.clone())
                }
                Place::There(addr) => peer::call(&self.cfg.link, &addr, app, binding, &action),
            };
            match r {
                Err(e) if e.status == MOVED && !forwarded => {
                    // It moved: forget where it was and look again.
                    let mut st = slot.state.lock().unwrap();
                    if !matches!(*st, State::Open(_)) {
                        *st = State::Closed;
                    }
                    last = e;
                }
                Err(e) => {
                    // A node that didn't answer may be gone: look it up
                    // again next time instead of trusting the cached place.
                    let mut st = slot.state.lock().unwrap();
                    if matches!(*st, State::Elsewhere { .. }) {
                        *st = State::Closed;
                    }
                    return Err(e);
                }
                ok => return ok,
            }
        }
        Err(KvError::unavailable(format!("the cell kept moving: {}", last.msg)))
    }

    fn locate(&self, slot: &Slot, forwarded: bool) -> Result<Place, KvError> {
        let mut st = slot.state.lock().unwrap();
        match &*st {
            State::Open(c) => return Ok(Place::Here(c.clone())),
            State::Elsewhere { addr, checked, .. } if !forwarded && now_ms() < checked + ELSEWHERE_FOR => {
                return Ok(Place::There(addr.clone()));
            }
            _ => {}
        }
        if !self.lease.valid() {
            return Err(KvError::unavailable(self.lease.unavailable()));
        }
        let prefix = cell_prefix(&slot.app, &slot.binding);
        for _ in 0..5 {
            let rec = owner::read(&*self.store, &prefix).map_err(KvError::unavailable)?;
            if let Some((o, _)) = &rec {
                if !o.node.is_empty() && o.node != self.cfg.node {
                    // A removed node may still run and renew its lease, but
                    // nobody asks it any more.
                    let removed = self.cfg.link.removed(&o.node);
                    let alive = if removed { None } else { owner::alive(&*self.store, &o.node).map_err(KvError::unavailable)? };
                    if let Some(l) = alive {
                        if forwarded {
                            return Err(KvError::moved());
                        }
                        let Some(addr) = self.cfg.link.address(&o.node, l.addr.as_deref()) else {
                            let left = l.expires_at.saturating_sub(now_ms()).div_ceil(1000);
                            return Err(KvError::unavailable(format!(
                                "{} of {} is held by node {}, {}. If that node stopped, this one takes over in {left}s",
                                slot.binding, slot.app, o.node, self.cfg.link.unreachable()
                            )));
                        };
                        *st = State::Elsewhere { addr: addr.clone(), checked: now_ms() };
                        return Ok(Place::There(addr));
                    }
                    say(Event::Info, &slot.app, format!("kv: taking over {} from node {} ({})", slot.binding, o.node, if removed { "it was removed" } else { "its lease ran out" }));
                }
            }
            if let Some(cell) = self.claim(slot, &prefix, rec)? {
                *st = State::Open(cell.clone());
                return Ok(Place::Here(cell));
            }
            // Another node claimed it first: look again.
        }
        Err(KvError::unavailable("could not claim the cell: other nodes kept claiming it"))
    }

    /// Where `app`'s `cell` is served: here (claimed if nobody has it) or on
    /// the node that owns it. For durable objects, whose requests run on the
    /// owner.
    pub fn place(&self, app: &str, cell: &str, forwarded: bool) -> Result<Place, KvError> {
        let slot = self.slot(app, cell);
        let p = self.locate(&slot, forwarded)?;
        if let Place::Here(c) = &p {
            c.mark_used();
        }
        Ok(p)
    }

    /// The cell, if this node serves it at `epoch`. A durable object's
    /// storage calls must reach the very activation that runs it: after a
    /// move (another epoch), they get 409 and the object starts over.
    pub fn local(&self, app: &str, cell: &str, epoch: u64) -> Result<Arc<Cell>, KvError> {
        let slot = self.slots.lock().unwrap().get(&(app.to_string(), cell.to_string())).cloned();
        let open = slot.and_then(|s| match &*s.state.lock().unwrap() {
            State::Open(c) if c.epoch() == epoch => Some(c.clone()),
            _ => None,
        });
        open.ok_or_else(|| KvError { status: 409, msg: format!("{cell} moved (it is no longer at epoch {epoch} here)") })
    }

    /// Forgets where another node's cell was, after that node failed.
    pub fn forget_place(&self, app: &str, cell: &str) {
        if let Some(s) = self.slots.lock().unwrap().get(&(app.to_string(), cell.to_string())) {
            let mut st = s.state.lock().unwrap();
            if matches!(*st, State::Elsewhere { .. }) {
                *st = State::Closed;
            }
        }
    }

    /// Records `app`'s bindings (when it starts), so its write count covers
    /// all of them.
    pub fn declare(self: &Arc<Self>, app: &str, bindings: &[String]) {
        self.declared.lock().unwrap().insert(app.to_string(), bindings.to_vec());
        // What it stored before this node started counts too, such as in
        // objects nobody has asked for since. There may be many: not here.
        if self.cfg.app_limit.is_some() && self.counted_files.lock().unwrap().insert(app.to_string()) {
            let (kv, app) = (self.clone(), app.to_string());
            let _ = std::thread::Builder::new().name("kv-count".into()).spawn(move || kv.count_files(&app));
        }
    }

    /// [`Kv::declare`] for bindings another app uses of `app`: its own stay.
    pub fn declare_more(self: &Arc<Self>, app: &str, bindings: &[String]) {
        let mut all = self.declared.lock().unwrap().get(app).cloned().unwrap_or_default();
        all.extend(bindings.iter().filter(|b| !all.contains(b)).cloned().collect::<Vec<_>>());
        self.declare(app, &all);
    }

    fn count_files(&self, app: &str) {
        for e in std::fs::read_dir(self.cfg.dir.join(app)).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if let Some(b) = name.strip_suffix(".redb") {
                if self.open_cell(app, b).is_none() {
                    self.counted(app, b);
                }
            }
        }
    }

    /// Bytes `app` stores in the cells this node knows of. Like its writes,
    /// one owned elsewhere counts as of when it was last here.
    pub fn stored(&self, app: &str) -> u64 {
        let slots: Vec<Arc<Slot>> = self.slots.lock().unwrap().values().filter(|s| s.app == app).cloned().collect();
        let mut open = HashSet::new();
        let mut total = 0;
        for s in &slots {
            if let Ok(st) = s.state.try_lock() {
                if let State::Open(c) = &*st {
                    total += c.bytes();
                    open.insert(s.binding.as_str());
                }
            }
        }
        let counts = self.counts.lock().unwrap();
        total + counts.iter().filter(|((a, b), _)| a == app && !open.contains(b.as_str())).map(|(_, s)| s.bytes).sum::<u64>()
    }

    /// Apps that may store no more (`full`) or write no more this month,
    /// because their team is over its quota; replaces those said before.
    pub fn hold(&self, full: Vec<String>, no_writes: Vec<String>) {
        *self.held.write().unwrap() = (full.into_iter().collect(), no_writes.into_iter().collect());
    }

    /// Writes what `app` stores in `cell`, unless it, its app or its team is
    /// full.
    pub fn store_in(&self, app: &str, cell: &Cell, ops: Vec<Op>) -> Result<(), KvError> {
        if self.held.read().unwrap().0.contains(app) && cell::added(&ops) > 0 && cell.growth(&ops)? > 0 {
            return Err(KvError::full(format!(
                "{app}'s team stores as much as it can. Delete some to make room; reads and deletes still work."
            )));
        }
        if let Some(max) = self.cfg.app_limit {
            let more = cell::added(&ops);
            let used = if more > 0 { self.stored(app) } else { 0 };
            if more > 0 && used + more > max {
                let growth = cell.growth(&ops)?;
                if growth > 0 && used + growth as u64 > max {
                    return Err(KvError::full(format!(
                        "{app} stores {used} of the {max} bytes it can. Delete some to make room; reads and deletes still work."
                    )));
                }
            }
        }
        cell.write_limited(ops)
    }

    /// Refuses `n` more writes once `app` would go over its month's limit.
    pub fn check_limit(&self, app: &str, n: u64) -> Result<(), KvError> {
        if self.held.read().unwrap().1.contains(app) {
            let now = now_ms();
            return Err(KvError::limited(format!(
                "{app}'s team has used its kv writes for {} (UTC). Writes work again on {}. Reads still work.",
                month(now),
                next_month(now)
            )));
        }
        let Some(limit) = self.cfg.write_limit else { return Ok(()) };
        let now = now_ms();
        let used = self.writes(app, &month(now));
        if used + n <= limit {
            return Ok(());
        }
        Err(KvError::limited(format!(
            "{app} has used its {limit} kv writes for {} (UTC). Writes work again on {}. Reads still work.",
            month(now),
            next_month(now)
        )))
    }

    /// Writes `app` made in `month`, over the cells this node has: open
    /// ones count live, others from the last count seen (or their file
    /// here). An app's cells normally live on the node that runs it; one
    /// owned elsewhere counts as of when it was last here.
    pub fn writes(&self, app: &str, month: &str) -> u64 {
        // Declared bindings this node knows nothing about yet: open them
        // here (they belong with the app), which brings their counts.
        let declared = self.declared.lock().unwrap().get(app).cloned().unwrap_or_default();
        for b in &declared {
            let known = self.slots.lock().unwrap().contains_key(&(app.to_string(), b.clone()))
                || self.counts.lock().unwrap().contains_key(&(app.to_string(), b.clone()))
                || self.path(app, b).exists();
            if !known {
                let _ = self.locate(&self.slot(app, b), false);
            }
        }
        self.known_writes(app, month, declared.is_empty())
    }

    /// Writes `app` made in `month` over the cells this node knows, without
    /// claiming any (for reports). `scan`: also read cell files here that no
    /// request touched since the node started.
    pub fn known_writes(&self, app: &str, month: &str, scan: bool) -> u64 {
        let slots: Vec<Arc<Slot>> = self.slots.lock().unwrap().values().filter(|s| s.app == app).cloned().collect();
        let mut seen = std::collections::HashSet::new();
        let mut total = 0;
        for s in &slots {
            seen.insert(s.binding.clone());
            if node_own(&s.binding) {
                continue;
            }
            let open = match s.state.try_lock() {
                Ok(st) => match &*st {
                    State::Open(c) => Some(c.clone()),
                    _ => None,
                },
                Err(_) => None,
            };
            total += match open {
                Some(c) => c.writes(month),
                None => self.counted(app, &s.binding).writes_in(month),
            };
        }
        // Cells that closed a while ago, whose slots are gone.
        for ((a, b), s) in self.counts.lock().unwrap().iter() {
            if a == app && !node_own(b) && seen.insert(b.clone()) {
                total += s.writes_in(month);
            }
        }
        // Cells with a file here that no request has touched since start
        // (only needed when the app's bindings aren't known).
        let dir = if scan { std::fs::read_dir(self.cfg.dir.join(app)).ok() } else { None };
        if let Some(dir) = dir {
            for e in dir.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if let Some(b) = name.strip_suffix(".redb").filter(|b| !seen.contains(*b) && !node_own(b)) {
                    total += self.counted(app, b).writes_in(month);
                }
            }
        }
        total
    }

    /// A closed cell's counts: remembered, or read once from its file.
    fn counted(&self, app: &str, binding: &str) -> Seen {
        let key = (app.to_string(), binding.to_string());
        if let Some(s) = self.counts.lock().unwrap().get(&key) {
            return s.clone();
        }
        let path = self.path(app, binding);
        let month = month(now_ms());
        let seen = match redb::Database::open(&path) {
            Ok(db) => Seen { writes: cell::month_writes(&db, &month), bytes: cell::stored_bytes(&db), month },
            // In use this moment: ask again next time.
            Err(_) if path.exists() => return Seen::default(),
            Err(_) => Seen { month, ..Seen::default() },
        };
        self.counts.lock().unwrap().entry(key).or_insert(seen).clone()
    }

    /// Keeps a closing cell's count for [`Kv::writes`].
    fn remember(&self, slot: &Slot, cell: &Cell) {
        let month = month(now_ms());
        let seen = Seen { writes: cell.writes(&month), bytes: cell.bytes(), month };
        self.counts.lock().unwrap().insert((slot.app.clone(), slot.binding.clone()), seen);
    }

    fn path(&self, app: &str, binding: &str) -> PathBuf {
        self.cfg.dir.join(app).join(format!("{binding}.redb"))
    }

    /// Rebuilds the cell from the bucket (on top of the local copy when it
    /// can) and claims it. Ok(None) if another node claimed it first.
    fn claim(&self, slot: &Slot, prefix: &str, rec: Option<(Owner, String)>) -> Result<Option<Arc<Cell>>, KvError> {
        let unavailable = KvError::unavailable;
        let path = self.path(&slot.app, &slot.binding);
        let db = cell::open_db(&path)?;
        let mut local = cell::local_state(&db)?;
        let (prev, tag) = match &rec {
            Some((o, t)) => (Some(o), Some(t.as_str())),
            None => (None, None),
        };
        let history = prev.map(|o| o.history.clone()).unwrap_or_default();

        // Our own writes from before a restart, not yet uploaded: they're
        // ours to upload while the record still names us at that epoch.
        if local.unshipped > 0 && prev.is_some_and(|o| o.node == self.cfg.node && o.epoch == local.epoch) {
            while cell::ship_once(&db, &*self.store, prefix, local.epoch, true).map_err(unavailable)?.is_some() {}
            local = cell::local_state(&db)?;
        }
        let trusted = local.unshipped == 0
            && ((local.txid == 0 && local.epoch == 0) || valid_snap(&history, &SnapName { txid: local.txid, epoch: local.epoch }));

        let names = |dir: &str| self.store.children(&format!("{prefix}{dir}/")).map_err(unavailable);
        let logs: Vec<LogName> = names("log")?.iter().filter_map(|n| LogName::parse(n)).collect();
        let snaps: Vec<SnapName> = names("snap")?.iter().filter_map(|n| SnapName::parse(n)).collect();
        let p = plan(&history, &snaps, &logs, trusted.then_some(local.txid)).map_err(unavailable)?;

        let fetch = |key: String| -> Result<Segment, KvError> {
            let b = self.store.get(&key).map_err(unavailable)?.ok_or_else(|| unavailable(format!("{key} vanished (compacted meanwhile?)")))?;
            Segment::decode(&b).map_err(|e| KvError::internal(format!("{key}: {e}")))
        };
        let mut segments = Vec::new();
        if let Some(s) = p.snapshot {
            segments.push(fetch(s.key(prefix))?);
        }
        for l in &p.logs {
            segments.push(fetch(l.key(prefix))?);
        }

        // Epochs before the newest snapshot no longer matter, even when
        // this claim caught up without reading it.
        let newest = snaps.iter().filter(|s| valid_snap(&history, s)).max().map(|s| (s.txid, s.epoch));
        let first = if prev.is_some() { 1 } else { log::first_epoch(&*self.store, &slot.app).map_err(unavailable)? };
        let next = owner::claimed(prev, first, &self.cfg.node, p.last + 1, newest);
        if !owner::write(&*self.store, prefix, &next, tag).map_err(unavailable)? {
            return Ok(None);
        }
        let fresh = !p.incremental;
        let replayed = segments.len();
        cell::rebuild(&db, fresh, &segments, p.last, next.epoch)?;
        if replayed > 0 || fresh && p.last > 0 {
            say(
                Event::Info,
                &slot.app,
                format!("kv: {} rebuilt from the bucket up to write {} ({replayed} segments)", slot.binding, p.last),
            );
        }
        Ok(Some(Cell::start(
            Opened {
                db,
                path,
                prefix: prefix.to_string(),
                name: slot.app.clone(),
                epoch: next.epoch,
                logs_since_snap: p.logs.len() as u64,
                max: self.cfg.store_limit,
            },
            self.store.clone(),
            self.lease.clone(),
            self.cfg.durability,
        )))
    }

    /// Closes a cell here and, if all its writes are in the bucket, lets
    /// other nodes take it without waiting for this node's lease.
    fn release(&self, slot: &Slot, wait: Duration) {
        let mut st = slot.state.lock().unwrap();
        let State::Open(cell) = std::mem::replace(&mut *st, State::Closed) else { return };
        let shipped = cell.close(wait);
        self.remember(slot, &cell);
        let epoch = cell.epoch();
        drop(cell);
        if !shipped || !self.lease.valid() {
            return;
        }
        let prefix = cell_prefix(&slot.app, &slot.binding);
        match owner::read(&*self.store, &prefix) {
            Ok(Some((o, tag))) if o.node == self.cfg.node && o.epoch == epoch => {
                let free = Owner { node: String::new(), ..o };
                if let Err(e) = owner::write(&*self.store, &prefix, &free, Some(&tag)) {
                    say(Event::Warn, &slot.app, format!("kv: letting {} go: {e}", slot.binding));
                }
            }
            Ok(_) => {}
            Err(e) => say(Event::Warn, &slot.app, format!("kv: letting {} go: {e}", slot.binding)),
        }
    }

    /// Lets one cell go now, so another node can take it.
    pub fn let_go(&self, app: &str, cell: &str) {
        let slot = self.slots.lock().unwrap().get(&(app.to_string(), cell.to_string())).cloned();
        if let Some(s) = slot {
            self.release(&s, Duration::from_secs(5));
        }
    }

    /// Closes every cell, letting go of those whose writes are all in the
    /// bucket. On shutdown.
    pub fn close_all(&self) {
        let slots: Vec<Arc<Slot>> = self.slots.lock().unwrap().values().cloned().collect();
        let (next, until) = (AtomicUsize::new(0), Instant::now() + CLOSE_ALL);
        std::thread::scope(|t| {
            for _ in 0..slots.len().min(CLOSE_AT_ONCE) {
                t.spawn(|| {
                    while let Some(s) = slots.get(next.fetch_add(1, Ordering::Relaxed)) {
                        let left = until.saturating_duration_since(Instant::now());
                        self.release(s, left.min(Duration::from_secs(5)));
                    }
                });
            }
        });
    }

    /// Drops the slots nobody uses of cells that aren't open here: names come
    /// from an app's visitors, and there's no end to them. Their counts stay,
    /// for the limits.
    fn drop_unused(&self, now: u64) {
        self.slots.lock().unwrap().retain(|key, s| {
            // No one else can get hold of it while the map is locked.
            if Arc::strong_count(s) > 1 {
                return true;
            }
            let idle = match &*s.state.lock().unwrap() {
                State::Open(_) => false,
                State::Closed => true,
                State::Elsewhere { checked, .. } => now >= checked + ELSEWHERE_FOR,
            };
            // Its writes are still to be counted from its file.
            let uncounted = || !self.counts.lock().unwrap().contains_key(key) && self.path(&key.0, &key.1).exists();
            !idle || uncounted()
        });
    }

    fn upkeep(&self) {
        let mut ticks = 0u64;
        loop {
            std::thread::sleep(Duration::from_secs(1));
            ticks += 1;
            let slots: Vec<Arc<Slot>> = self.slots.lock().unwrap().values().cloned().collect();
            let fenced = !self.lease.valid();
            let now = now_ms();
            for s in slots {
                let open = match &*s.state.lock().unwrap() {
                    State::Open(c) => Some(c.clone()),
                    _ => None,
                };
                let Some(cell) = open else { continue };
                if fenced {
                    // Another node may take it soon: stop now.
                    let mut st = s.state.lock().unwrap();
                    *st = State::Closed;
                    cell.close(Duration::ZERO);
                    self.remember(&s, &cell);
                    continue;
                }
                let idle = now.saturating_sub(cell.last_used.load(std::sync::atomic::Ordering::Relaxed));
                if idle >= self.cfg.release_after.as_millis() as u64 && !cell.pinned() {
                    drop(cell);
                    self.release(&s, Duration::from_secs(5));
                } else if ticks.is_multiple_of(60) {
                    if let Err(e) = cell.sweep(10_000) {
                        say(Event::Warn, &s.app, format!("kv sweep: {}", e.msg));
                    }
                }
            }
            if ticks.is_multiple_of(60) {
                self.drop_unused(now);
            }
        }
    }

    /// Deletes everything `app` stored, here and in the bucket.
    pub fn remove_app(&self, app: &str) -> Result<(), String> {
        let slots: Vec<Arc<Slot>> = {
            let mut all = self.slots.lock().unwrap();
            let mine: Vec<_> = all.keys().filter(|(a, _)| a == app).cloned().collect();
            mine.into_iter().filter_map(|k| all.remove(&k)).collect()
        };
        for s in slots {
            if let State::Open(c) = std::mem::replace(&mut *s.state.lock().unwrap(), State::Closed) {
                c.close(Duration::ZERO);
            }
        }
        self.counts.lock().unwrap().retain(|(a, _), _| a != app);
        self.counted_files.lock().unwrap().remove(app);
        let dir = self.cfg.dir.join(app);
        if dir.exists() {
            std::fs::remove_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        log::erase(&*self.store, app)
    }

    /// Lets every cell of `app` go: it went offline. Nothing is deleted.
    pub fn rest(&self, app: &str) {
        let slots: Vec<Arc<Slot>> = self.slots.lock().unwrap().values().filter(|s| s.app == app).cloned().collect();
        for s in slots {
            self.release(&s, Duration::from_secs(5));
        }
    }

    /// Apps with a copy of their data on this node's disk.
    pub fn local_apps(&self) -> Vec<String> {
        let dirs = std::fs::read_dir(&self.cfg.dir).into_iter().flatten().flatten().filter(|e| e.path().is_dir());
        dirs.filter_map(|e| e.file_name().into_string().ok()).collect()
    }

    fn run(&self, app: &str, cell: &Cell, action: Action) -> Result<Outcome, KvError> {
        match action {
            Action::Get(k) => cell.get(k.as_bytes()).map(Outcome::Value),
            Action::Put(k, v, ttl) => {
                let at = ttl.map_or(0, |t| now_ms() + t.max(MIN_TTL).as_millis() as u64);
                self.store_in(app, cell, vec![Op::Put(k.into_bytes(), at, v)]).map(|_| Outcome::Done)
            }
            Action::Delete(k) => self.store_in(app, cell, vec![Op::Delete(k.into_bytes())]).map(|_| Outcome::Done),
            Action::List { prefix, cursor, limit } => cell.list(&prefix, cursor.as_deref(), limit).map(Outcome::Page),
        }
    }
}

impl Seen {
    fn writes_in(&self, month: &str) -> u64 {
        if self.month == month { self.writes } else { 0 }
    }
}

/// This node's id, kept in `dir/node-id` so it survives restarts (and its
/// cells are still its own).
pub fn node_id(dir: &std::path::Path) -> Result<String, String> {
    let path = dir.join("node-id");
    if let Ok(id) = std::fs::read_to_string(&path) {
        let id = id.trim().to_string();
        if store::valid_name(&id) {
            return Ok(id);
        }
    }
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos());
    h.write_u32(std::process::id());
    let id = format!("n{:012x}", h.finish() & 0xffff_ffff_ffff);
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    std::fs::write(&path, &id).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(id)
}

#[cfg(test)]
mod tests;
