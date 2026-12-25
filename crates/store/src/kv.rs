//! A kv cell (one app's binding) as kept in the bucket, and how to rebuild
//! it from there. The runtime writes it (`runtime::platform::kv`); the
//! deploy service reads it to show an app's stores in the console.
//!
//! ```text
//! kv/cells/<app>/<BINDING>/owner.json                    who owns it (see owner.rs)
//! kv/cells/<app>/<BINDING>/log/<first>-<last>-<epoch>    writes first..=last
//! kv/cells/<app>/<BINDING>/snap/<txid>-<epoch>           every live key as of txid
//! ```
//!
//! Numbers are 16 hex digits, so names sort in order. Each commit on the
//! owner is one transaction id (txid); a log segment holds a run of them,
//! a snapshot the whole cell. Every segment is named with the epoch of the
//! owner that wrote it, and the owner record says which txids each epoch may
//! write (see [`Epoch`]): a node that lost the cell but doesn't know it yet
//! can still upload, but its segments are ignored.
//!
//! Replaying a run of writes on a state that already contains some of them
//! gives the same result (each op sets or removes a key outright), so
//! segments may overlap.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const MAGIC: &[u8; 6] = b"DODKV1";
const LOG: u8 = b'L';
const SNAP: u8 = b'S';

#[derive(Debug, Clone, PartialEq)]
pub enum Op {
    /// Key, expiry (ms since the epoch, 0 = never), value.
    Put(Vec<u8>, u64, Vec<u8>),
    Delete(Vec<u8>),
    /// Not a key: the cell's write count for a month (`2026-11`), as a
    /// total, so replaying it twice changes nothing. It travels with the
    /// cell, so the count survives restarts and moves to other nodes.
    Count(String, u64),
    /// Not a key: the cell's alarm (a durable object's), ms since the epoch;
    /// 0 = none.
    Alarm(u64),
}

/// One epoch of the cell: the owner that claimed it as `epoch` writes txids
/// from `from` until the next epoch's `from`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Epoch {
    pub epoch: u64,
    pub from: u64,
}

/// `owner.json`: who owns the cell, and which txids each epoch wrote.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Owner {
    /// The owning node; empty once it let the cell go.
    pub node: String,
    pub epoch: u64,
    pub history: Vec<Epoch>,
}

/// A log segment's or snapshot's name, parsed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct LogName {
    pub first: u64,
    pub last: u64,
    pub epoch: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct SnapName {
    pub txid: u64,
    pub epoch: u64,
}

impl LogName {
    pub fn key(&self, cell: &str) -> String {
        format!("{cell}log/{:016x}-{:016x}-{:016x}", self.first, self.last, self.epoch)
    }
    pub fn parse(name: &str) -> Option<LogName> {
        let mut p = name.split('-').map(|h| u64::from_str_radix(h, 16).ok());
        let n = LogName { first: p.next()??, last: p.next()??, epoch: p.next()?? };
        (p.next().is_none() && n.first <= n.last).then_some(n)
    }
}

impl SnapName {
    pub fn key(&self, cell: &str) -> String {
        format!("{cell}snap/{:016x}-{:016x}", self.txid, self.epoch)
    }
    pub fn parse(name: &str) -> Option<SnapName> {
        let mut p = name.split('-').map(|h| u64::from_str_radix(h, 16).ok());
        let n = SnapName { txid: p.next()??, epoch: p.next()?? };
        p.next().is_none().then_some(n)
    }
}

/// The txids `epoch` may write: `from..until`.
fn range(history: &[Epoch], epoch: u64) -> Option<(u64, u64)> {
    let i = history.iter().position(|h| h.epoch == epoch)?;
    let until = history.get(i + 1).map_or(u64::MAX, |n| n.from);
    Some((history[i].from, until))
}

pub fn valid_log(history: &[Epoch], l: &LogName) -> bool {
    range(history, l.epoch).is_some_and(|(from, until)| l.first >= from && l.last < until)
}

/// A snapshot is the state after `txid`; its epoch may take one just after
/// claiming (`from - 1`).
pub fn valid_snap(history: &[Epoch], s: &SnapName) -> bool {
    range(history, s.epoch).is_some_and(|(from, until)| s.txid + 1 >= from && s.txid < until)
}

/// What to read to rebuild a cell.
#[derive(Debug, PartialEq)]
pub struct Plan {
    /// Start from this snapshot, or from empty (or the local copy, see
    /// `incremental`).
    pub snapshot: Option<SnapName>,
    pub logs: Vec<LogName>,
    /// The cell's last txid once they're applied.
    pub last: u64,
    /// Applied on top of the local copy rather than from scratch.
    pub incremental: bool,
}

/// Picks segments to replay. With `local` (the txid of a copy this node
/// still has, known to be valid), tries to only catch up on top of it.
pub fn plan(history: &[Epoch], snaps: &[SnapName], logs: &[LogName], local: Option<u64>) -> Result<Plan, String> {
    let logs: Vec<LogName> = logs.iter().filter(|l| valid_log(history, l)).copied().collect();
    let snaps: Vec<SnapName> = snaps.iter().filter(|s| valid_snap(history, s)).copied().collect();
    let newest = logs.iter().map(|l| l.last).chain(snaps.iter().map(|s| s.txid)).max().unwrap_or(0);

    let chain = |mut at: u64| {
        let mut picked = Vec::new();
        // The segment that starts at or before the next txid and reaches furthest.
        while let Some(l) = logs.iter().filter(|l| l.first <= at + 1 && l.last > at).max_by_key(|l| l.last) {
            picked.push(*l);
            at = l.last;
        }
        (picked, at)
    };

    if let Some(local) = local {
        let (picked, at) = chain(local);
        if at >= newest {
            return Ok(Plan { snapshot: None, logs: picked, last: at, incremental: true });
        }
    }
    let snapshot = snaps.iter().max().copied();
    let (picked, at) = chain(snapshot.map_or(0, |s| s.txid));
    if at < newest {
        return Err(format!("the cell's history has a gap after txid {at} (newest is {newest})"));
    }
    Ok(Plan { snapshot, logs: picked, last: at, incremental: false })
}

/// A segment's contents: its kind, epoch, txid range and ops, then a
/// checksum of everything before it.
pub struct Segment {
    pub snapshot: bool,
    pub epoch: u64,
    pub first: u64,
    pub last: u64,
    pub ops: Vec<Op>,
}

pub fn encode_ops(ops: &[Op], out: &mut Vec<u8>) {
    for op in ops {
        match op {
            Op::Put(k, exp, v) => {
                out.push(b'P');
                out.extend_from_slice(&(k.len() as u32).to_be_bytes());
                out.extend_from_slice(k);
                out.extend_from_slice(&exp.to_be_bytes());
                out.extend_from_slice(&(v.len() as u32).to_be_bytes());
                out.extend_from_slice(v);
            }
            Op::Delete(k) => {
                out.push(b'D');
                out.extend_from_slice(&(k.len() as u32).to_be_bytes());
                out.extend_from_slice(k);
            }
            Op::Alarm(at) => {
                out.push(b'A');
                out.extend_from_slice(&0u32.to_be_bytes());
                out.extend_from_slice(&at.to_be_bytes());
            }
            Op::Count(month, n) => {
                out.push(b'C');
                out.extend_from_slice(&(month.len() as u32).to_be_bytes());
                out.extend_from_slice(month.as_bytes());
                out.extend_from_slice(&n.to_be_bytes());
            }
        }
    }
}

pub fn decode_ops(mut b: &[u8]) -> Result<Vec<Op>, String> {
    fn take<'a>(b: &mut &'a [u8], n: usize) -> Result<&'a [u8], String> {
        if b.len() < n {
            return Err("truncated".into());
        }
        let (h, t) = b.split_at(n);
        *b = t;
        Ok(h)
    }
    fn u32_(b: &mut &[u8]) -> Result<usize, String> {
        Ok(u32::from_be_bytes(take(b, 4)?.try_into().unwrap()) as usize)
    }
    let mut ops = Vec::new();
    while !b.is_empty() {
        let tag = take(&mut b, 1)?[0];
        let n = u32_(&mut b)?;
        let k = take(&mut b, n)?.to_vec();
        ops.push(match tag {
            b'P' => {
                let exp = u64::from_be_bytes(take(&mut b, 8)?.try_into().unwrap());
                let n = u32_(&mut b)?;
                Op::Put(k, exp, take(&mut b, n)?.to_vec())
            }
            b'D' => Op::Delete(k),
            b'A' => Op::Alarm(u64::from_be_bytes(take(&mut b, 8)?.try_into().unwrap())),
            b'C' => Op::Count(
                String::from_utf8(k).map_err(|_| "bad month".to_string())?,
                u64::from_be_bytes(take(&mut b, 8)?.try_into().unwrap()),
            ),
            t => return Err(format!("unknown op {t}")),
        });
    }
    Ok(ops)
}

/// FNV-1a: catches a truncated or damaged object, cheaply.
fn checksum(b: &[u8]) -> u64 {
    b.iter().fold(0xcbf29ce484222325, |h, &x| (h ^ x as u64).wrapping_mul(0x100000001b3))
}

impl Segment {
    /// `ops` is already encoded (with [`encode_ops`]), as the outbox keeps it.
    pub fn encode(snapshot: bool, epoch: u64, first: u64, last: u64, ops: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(ops.len() + 40);
        Segment::begin(snapshot, epoch, first, last, &mut out);
        out.extend_from_slice(ops);
        Segment::end(&mut out);
        out
    }

    /// What comes before the ops: [`Segment::encode`] in steps, for a
    /// snapshot too big to have in memory twice. Then [`encode_ops`] adds
    /// the ops, and [`Segment::end`] closes it.
    pub fn begin(snapshot: bool, epoch: u64, first: u64, last: u64, out: &mut Vec<u8>) {
        out.extend_from_slice(MAGIC);
        out.push(if snapshot { SNAP } else { LOG });
        for n in [epoch, first, last] {
            out.extend_from_slice(&n.to_be_bytes());
        }
    }

    pub fn end(out: &mut Vec<u8>) {
        let sum = checksum(out);
        out.extend_from_slice(&sum.to_be_bytes());
    }

    pub fn decode(b: &[u8]) -> Result<Segment, String> {
        if b.len() < 39 || &b[..6] != MAGIC {
            return Err("not a kv segment".into());
        }
        let (body, sum) = b.split_at(b.len() - 8);
        if checksum(body) != u64::from_be_bytes(sum.try_into().unwrap()) {
            return Err("checksum mismatch".into());
        }
        let n = |i: usize| u64::from_be_bytes(body[i..i + 8].try_into().unwrap());
        Ok(Segment {
            snapshot: match body[6] {
                LOG => false,
                SNAP => true,
                k => return Err(format!("unknown segment kind {k}")),
            },
            epoch: n(7),
            first: n(15),
            last: n(23),
            ops: decode_ops(&body[31..])?,
        })
    }
}

/// Where durable objects' alarms wait to fire: `kv/alarms/<app>@<BINDING>@<id>@<at>`
/// (`at` in ms since the epoch, 16 hex digits). One per object with an alarm.
pub const ALARMS: &str = "kv/alarms/";

/// The binding of the cells that keep `[[cron]]` jobs' next runs (`cron.<id>`),
/// one per job. Lower case, so no app's own binding can be it.
pub const CRON: &str = "cron";
/// The same for `[[queue]]`s and their messages (`queue.<id>`).
pub const QUEUE: &str = "queue";

/// A binding only the node uses.
pub fn reserved(binding: &str) -> bool {
    binding == CRON || binding == QUEUE
}

/// A wake entry's key.
pub fn wake_key(app: &str, binding: &str, id: &str, at: u64) -> String {
    format!("{ALARMS}{app}@{binding}@{id}@{at:016x}")
}

/// (app, binding, id, at) from a wake entry's name.
pub fn parse_wake(name: &str) -> Option<(String, String, String, u64)> {
    let mut p = name.split('@');
    let (app, binding, id, at) = (p.next()?, p.next()?, p.next()?, p.next()?);
    if p.next().is_some() || !crate::valid_name(app) || !(reserved(binding) || crate::settings::valid_binding(binding)) || !valid_id(id) {
        return None;
    }
    Some((app.into(), binding.into(), id.into(), u64::from_str_radix(at, 16).ok()?))
}

/// An object's id from its name: the same name reaches the same object from
/// every node. 64 hex digits.
pub fn id_from_name(binding: &str, name: &str) -> String {
    let mut h = Sha256::new();
    h.update(binding.as_bytes());
    h.update([0]);
    h.update(name.as_bytes());
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

pub fn valid_id(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// `kv/cells/<app>/<BINDING>/`.
pub fn cell_prefix(app: &str, binding: &str) -> String {
    format!("kv/cells/{app}/{binding}/")
}

/// The bindings of `app` that have data in the bucket.
pub fn bindings(store: &dyn crate::blob::BlobStore, app: &str) -> Result<Vec<String>, String> {
    store.children(&format!("kv/cells/{app}/"))
}

fn erased_key(app: &str) -> String {
    format!("kv/erased/{app}")
}

/// Deletes everything `app` stored in the bucket: its cells and alarms.
pub fn erase(store: &dyn crate::blob::BlobStore, app: &str) -> Result<(), String> {
    fn tree(store: &dyn crate::blob::BlobStore, prefix: &str) -> Result<(), String> {
        for name in store.children(prefix)? {
            let key = format!("{prefix}{name}");
            tree(store, &format!("{key}/"))?;
            store.delete(&key)?;
        }
        Ok(())
    }
    // First, so a cell made from now on can't be taken for an old one.
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
    let base = now.max(first_epoch(store, app)?);
    store.put(&erased_key(app), base.to_string().as_bytes())?;
    tree(store, &format!("kv/cells/{app}/"))?;
    store.delete(&format!("kv/cells/{app}"))?;
    // Its alarms, so no node tries to wake it.
    for name in store.children(ALARMS)? {
        if parse_wake(&name).is_some_and(|(a, ..)| a == app) {
            store.delete(&format!("{ALARMS}{name}"))?;
        }
    }
    Ok(())
}

/// The epoch a new cell of `app` starts at: 1, or after [`erase`] a number no
/// earlier cell reached, so a copy on a node that slept through it never
/// matches.
pub fn first_epoch(store: &dyn crate::blob::BlobStore, app: &str) -> Result<u64, String> {
    let Some(b) = store.get(&erased_key(app))? else { return Ok(1) };
    std::str::from_utf8(&b).ok().and_then(|t| t.parse::<u64>().ok()).map(|n| n + 1).ok_or_else(|| format!("{}: not a number", erased_key(app)))
}

/// Where a cell's current state is in the bucket.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub owner: Owner,
    /// The keys of the snapshot and logs to replay, in order. Equal keys
    /// mean the cell didn't change.
    pub keys: Vec<String>,
    pub txid: u64,
}

/// Who has a cell; None if it was never written.
pub fn owner(store: &dyn crate::blob::BlobStore, app: &str, binding: &str) -> Result<Option<Owner>, String> {
    let key = format!("{}owner.json", cell_prefix(app, binding));
    let Some(b) = store.get(&key)? else { return Ok(None) };
    serde_json::from_slice(&b).map(Some).map_err(|e| format!("{key}: {e}"))
}

/// Finds a cell's segments; None if it was never written.
pub fn find(store: &dyn crate::blob::BlobStore, app: &str, binding: &str) -> Result<Option<Found>, String> {
    let prefix = cell_prefix(app, binding);
    let Some(owner) = owner(store, app, binding)? else { return Ok(None) };
    let logs: Vec<LogName> = store.children(&format!("{prefix}log/"))?.iter().filter_map(|n| LogName::parse(n)).collect();
    let snaps: Vec<SnapName> = store.children(&format!("{prefix}snap/"))?.iter().filter_map(|n| SnapName::parse(n)).collect();
    let p = plan(&owner.history, &snaps, &logs, None)?;
    let keys = p.snapshot.map(|s| s.key(&prefix)).into_iter().chain(p.logs.iter().map(|l| l.key(&prefix))).collect();
    Ok(Some(Found { owner, keys, txid: p.last }))
}

/// A cell as the bucket has it: what every node would rebuild.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct View {
    /// key -> (expiry in ms since the epoch, 0 = never; value). Expired
    /// keys may still be here: check the expiry.
    pub data: std::collections::BTreeMap<Vec<u8>, (u64, Vec<u8>)>,
    /// Writes per month (`2026-11`).
    pub counts: std::collections::HashMap<String, u64>,
    /// A durable object's alarm, ms since the epoch.
    pub alarm: Option<u64>,
}

/// Downloads and replays what [`find`] found.
pub fn read(store: &dyn crate::blob::BlobStore, found: &Found) -> Result<View, String> {
    let mut v = View::default();
    for key in &found.keys {
        let b = store.get(key)?.ok_or_else(|| format!("{key} vanished (compacted meanwhile?)"))?;
        for op in Segment::decode(&b).map_err(|e| format!("{key}: {e}"))?.ops {
            match op {
                Op::Put(k, at, val) => {
                    v.data.insert(k, (at, val));
                }
                Op::Delete(k) => {
                    v.data.remove(&k);
                }
                Op::Count(m, n) => {
                    v.counts.insert(m, n);
                }
                Op::Alarm(at) => v.alarm = (at != 0).then_some(at),
            }
        }
    }
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn l(first: u64, last: u64, epoch: u64) -> LogName {
        LogName { first, last, epoch }
    }

    #[test]
    fn names_round_trip_and_sort() {
        let n = l(1, 255, 3);
        let key = n.key("kv/cells/a/B/");
        assert_eq!(key, "kv/cells/a/B/log/0000000000000001-00000000000000ff-0000000000000003");
        assert_eq!(LogName::parse(key.rsplit('/').next().unwrap()), Some(n));
        assert_eq!(LogName::parse("1-0-1"), None);
        assert_eq!(LogName::parse("x"), None);
        let s = SnapName { txid: 9, epoch: 2 };
        assert_eq!(SnapName::parse(s.key("").strip_prefix("snap/").unwrap()), Some(s));
    }

    #[test]
    fn segments_round_trip_and_catch_damage() {
        let ops = vec![
            Op::Put(b"k".to_vec(), 7, b"v".to_vec()),
            Op::Delete(b"gone".to_vec()),
            Op::Put(vec![], 0, vec![]),
            Op::Count("2026-11".into(), 42),
            Op::Alarm(1_800_000_000_000),
        ];
        let mut enc = Vec::new();
        encode_ops(&ops, &mut enc);
        let b = Segment::encode(false, 4, 10, 12, &enc);
        let s = Segment::decode(&b).unwrap();
        assert_eq!((s.snapshot, s.epoch, s.first, s.last), (false, 4, 10, 12));
        assert_eq!(s.ops, ops);
        let mut bad = b.clone();
        bad[35] ^= 1;
        assert!(Segment::decode(&bad).is_err());
        assert!(Segment::decode(&b[..b.len() - 1]).is_err());
    }

    #[test]
    fn plans_a_chain() {
        let h = [Epoch { epoch: 1, from: 1 }];
        let p = plan(&h, &[], &[l(1, 3, 1), l(4, 4, 1), l(5, 9, 1)], None).unwrap();
        assert_eq!(p.logs, [l(1, 3, 1), l(4, 4, 1), l(5, 9, 1)]);
        assert_eq!(p.last, 9);
        // Nothing yet.
        assert_eq!(plan(&h, &[], &[], None).unwrap().last, 0);
        // A gap.
        assert!(plan(&h, &[], &[l(1, 3, 1), l(5, 9, 1)], None).is_err());
        // Overlaps (a segment re-sent after a crash) take the furthest.
        let p = plan(&h, &[], &[l(1, 3, 1), l(2, 6, 1), l(1, 4, 1)], None).unwrap();
        assert_eq!(p.logs, [l(1, 4, 1), l(2, 6, 1)]);
    }

    #[test]
    fn starts_from_the_newest_snapshot() {
        let h = [Epoch { epoch: 1, from: 1 }];
        let s = SnapName { txid: 5, epoch: 1 };
        let p = plan(&h, &[SnapName { txid: 2, epoch: 1 }, s], &[l(4, 6, 1), l(7, 7, 1)], None).unwrap();
        assert_eq!((p.snapshot, p.logs, p.last), (Some(s), vec![l(4, 6, 1), l(7, 7, 1)], 7));
    }

    #[test]
    fn ignores_what_a_replaced_owner_wrote() {
        // Epoch 1 wrote 1..=5; epoch 2 claimed from 6. Epoch 1 didn't know
        // and wrote 6..=8, and a snapshot at 8: all ignored.
        let h = [Epoch { epoch: 1, from: 1 }, Epoch { epoch: 2, from: 6 }];
        let logs = [l(1, 5, 1), l(6, 8, 1), l(6, 7, 2), l(5, 6, 1)];
        let p = plan(&h, &[SnapName { txid: 8, epoch: 1 }], &logs, None).unwrap();
        assert_eq!((p.snapshot, p.logs, p.last), (None, vec![l(1, 5, 1), l(6, 7, 2)], 7));
    }

    #[test]
    fn catches_up_a_local_copy() {
        let h = [Epoch { epoch: 1, from: 1 }, Epoch { epoch: 2, from: 11 }];
        let snaps = [SnapName { txid: 10, epoch: 1 }];
        // Up to date.
        let p = plan(&h, &snaps, &[l(11, 12, 2)], Some(12)).unwrap();
        assert_eq!((p.incremental, p.logs.len(), p.last), (true, 0, 12));
        // Behind: only the missing logs.
        let p = plan(&h, &snaps, &[l(1, 10, 1), l(11, 12, 2)], Some(8)).unwrap();
        assert_eq!((p.incremental, p.logs, p.last), (true, vec![l(1, 10, 1), l(11, 12, 2)], 12));
        // Too far behind (logs compacted away): from the snapshot.
        let p = plan(&h, &snaps, &[l(11, 12, 2)], Some(3)).unwrap();
        assert_eq!((p.incremental, p.snapshot, p.last), (false, Some(snaps[0]), 12));
    }
}
