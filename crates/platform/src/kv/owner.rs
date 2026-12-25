//! Who owns what, agreed through the bucket alone.
//!
//! **Node leases.** Each node writes `kv/nodes/<id>.json` every
//! [`RENEW_EVERY`], saying it is alive until now + [`LEASE`] and where other
//! nodes reach it. A node that hasn't renewed for [`SELF_FENCE`] stops
//! serving every cell (reads too) before anyone else may take its cells over,
//! which is only once its lease has run out. So two nodes never both answer
//! for a cell, as long as clocks are within LEASE - SELF_FENCE of each other.
//!
//! **Cell owners.** `kv/cells/<app>/<BINDING>/owner.json` names the node that
//! owns the cell, its epoch, and each epoch's first txid (see `log.rs`). It
//! only changes by a conditional write, so of two nodes claiming a cell at
//! once, one wins and the other forwards to it.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use store::blob::BlobStore;

use super::log::Epoch;
use super::now_ms;

/// How long a lease lasts.
pub const LEASE: Duration = Duration::from_secs(10);
/// How often it's renewed.
pub const RENEW_EVERY: Duration = Duration::from_secs(2);
/// A node stops serving if its last successful renewal started this long ago.
pub const SELF_FENCE: Duration = Duration::from_secs(7);

pub use store::kv::Owner;

/// `kv/nodes/<id>.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NodeLease {
    pub node: String,
    /// Where other nodes forward requests: `http://10.0.0.2:8091`.
    pub addr: Option<String>,
    /// ms since the epoch.
    pub expires_at: u64,
}

/// This node's lease.
pub struct Lease {
    pub node: String,
    pub addr: Option<String>,
    store: Arc<dyn BlobStore>,
    /// Serving is allowed until this time (ms, local clock).
    valid_until: AtomicU64,
    /// Why the last renewal failed, for error messages.
    error: Mutex<Option<String>>,
    stopped: AtomicBool,
}

pub fn node_key(node: &str) -> String {
    format!("kv/nodes/{node}.json")
}

impl Lease {
    pub fn new(node: String, addr: Option<String>, store: Arc<dyn BlobStore>) -> Arc<Lease> {
        Arc::new(Lease { node, addr, store, valid_until: AtomicU64::new(0), error: Mutex::new(None), stopped: AtomicBool::new(false) })
    }

    /// Writes the lease once. On success, serving is allowed until
    /// SELF_FENCE after the attempt started.
    pub fn renew(&self) -> Result<(), String> {
        if self.stopped.load(Ordering::SeqCst) {
            return Err("this node is stopping".into());
        }
        let started = now_ms();
        let rec = NodeLease { node: self.node.clone(), addr: self.addr.clone(), expires_at: started + LEASE.as_millis() as u64 };
        let r = self.store.put(&node_key(&self.node), &serde_json::to_vec(&rec).unwrap());
        match &r {
            Ok(()) => {
                self.valid_until.fetch_max(started + SELF_FENCE.as_millis() as u64, Ordering::SeqCst);
                *self.error.lock().unwrap() = None;
            }
            Err(e) => *self.error.lock().unwrap() = Some(e.clone()),
        }
        r
    }

    /// Renews in the background, forever.
    pub fn keep(self: &Arc<Self>) {
        let me = self.clone();
        std::thread::Builder::new()
            .name("kv-lease".into())
            .spawn(move || loop {
                std::thread::sleep(RENEW_EVERY);
                let was = me.valid();
                match me.renew() {
                    Ok(()) if !was => nodelog::log::log(
                        nodelog::log::Event::Info,
                        "-",
                        "kv: reached the bucket again; serving kv",
                    ),
                    Err(e) if was && !me.valid() => nodelog::log::log(
                        nodelog::log::Event::Warn,
                        "-",
                        format!("kv: cannot renew this node's lease, so kv is paused: {e}"),
                    ),
                    _ => {}
                }
            })
            .expect("spawn kv-lease");
    }

    /// Whether this node may serve its cells right now.
    pub fn valid(&self) -> bool {
        now_ms() < self.valid_until.load(Ordering::SeqCst)
    }

    /// The error to answer with while not valid.
    pub fn unavailable(&self) -> String {
        match self.error.lock().unwrap().as_deref() {
            Some(e) => format!("kv is paused on this node: it cannot reach the bucket ({e})"),
            None => "kv is paused on this node: it hasn't reached the bucket yet".into(),
        }
    }

    /// Stops serving and renewing: what a node that died looks like from
    /// inside. (Others still wait for the lease in the bucket to run out.)
    pub fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        self.valid_until.store(0, Ordering::SeqCst);
    }
}

/// Another node's lease, if it is still alive.
pub fn alive(store: &dyn BlobStore, node: &str) -> Result<Option<NodeLease>, String> {
    let Some(b) = store.get(&node_key(node))? else { return Ok(None) };
    let rec: NodeLease = serde_json::from_slice(&b).map_err(|e| format!("{}: {e}", node_key(node)))?;
    Ok((rec.expires_at > now_ms()).then_some(rec))
}

/// The owner record and its version tag.
pub fn read(store: &dyn BlobStore, cell: &str) -> Result<Option<(Owner, String)>, String> {
    let key = format!("{cell}owner.json");
    let Some((b, tag)) = store.get_tagged(&key)? else { return Ok(None) };
    let o = serde_json::from_slice(&b).map_err(|e| format!("{key}: {e}"))?;
    Ok(Some((o, tag)))
}

/// Replaces the owner record if it's still at `expect`. Ok(false) if
/// another node changed it first.
pub fn write(store: &dyn BlobStore, cell: &str, o: &Owner, expect: Option<&str>) -> Result<bool, String> {
    let key = format!("{cell}owner.json");
    Ok(store.put_if(&key, &serde_json::to_vec(o).unwrap(), expect)?.is_some())
}

/// The record after `node` claims the cell, its writes starting at `from`.
/// Drops epochs that can no longer matter: those that wrote nothing, and
/// those that ended before `snapshot` (txid, epoch), where a rebuild starts.
/// `first`: a new cell's epoch.
pub fn claimed(prev: Option<&Owner>, first: u64, node: &str, from: u64, snapshot: Option<(u64, u64)>) -> Owner {
    let epoch = prev.map_or(first, |p| p.epoch + 1);
    let history: Vec<Epoch> = prev.map(|p| p.history.clone()).unwrap_or_default();
    let untils: Vec<u64> = history.iter().skip(1).map(|h| h.from).chain([from]).collect();
    let mut history: Vec<Epoch> = history
        .into_iter()
        .zip(untils)
        .filter(|(h, until)| match snapshot {
            Some((_, e)) if h.epoch == e => true,
            // Nothing after the snapshot.
            Some((txid, _)) if *until <= txid + 1 => false,
            // Wrote nothing.
            _ => *until > h.from,
        })
        .map(|(h, _)| h)
        .collect();
    history.push(Epoch { epoch, from });
    Owner { node: node.to_string(), epoch, history }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claims_bump_the_epoch_and_trim_history() {
        let a = claimed(None, 1, "a", 1, None);
        assert_eq!(a, Owner { node: "a".into(), epoch: 1, history: vec![Epoch { epoch: 1, from: 1 }] });
        let b = claimed(Some(&a), 1, "b", 11, None);
        assert_eq!(b.epoch, 2);
        assert_eq!(b.history, [Epoch { epoch: 1, from: 1 }, Epoch { epoch: 2, from: 11 }]);
        // A snapshot at 20 (in epoch 2): epoch 1 can't matter any more.
        let c = claimed(Some(&b), 1, "a", 31, Some((20, 2)));
        assert_eq!(c.history, [Epoch { epoch: 2, from: 11 }, Epoch { epoch: 3, from: 31 }]);
        // Epoch 4 wrote nothing (claimed at 31, next claim also from 31).
        let d = claimed(Some(&c), 1, "b", 31, Some((20, 2)));
        let e = claimed(Some(&d), 1, "a", 31, Some((20, 2)));
        assert_eq!(e.history, [Epoch { epoch: 2, from: 11 }, Epoch { epoch: 5, from: 31 }]);
    }
}
