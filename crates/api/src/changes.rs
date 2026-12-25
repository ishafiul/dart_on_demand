//! Tells nodes the moment an app's live version or env changes, so they
//! don't re-read the bucket every second (each read is an S3/R2 request).
//!
//! Every deploy, rollback, removal and env change goes through this service,
//! so it knows of every change. A node waits on `GET /v1/node/changes`
//! (held open up to ~25 s) and reads only the apps named in the answer.
//! The feed lives in memory: `epoch` changes when the service restarts, and
//! a node seeing a new epoch (or one too far behind) re-reads everything.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::Duration;

use serde::Serialize;
use tokio::sync::watch;
use utoipa::ToSchema;

/// Changes remembered; a node further behind re-reads everything.
const KEEP: usize = 1000;

/// What changed since a node's last look.
#[derive(Serialize, ToSchema, Debug, PartialEq)]
pub struct Changes {
    /// This run of the service; send it back with `after`.
    pub epoch: String,
    /// The newest change; send it back as `after`.
    pub seq: u64,
    /// Apps whose live version or env changed: re-read their `current.json`.
    pub apps: Vec<String>,
    /// Re-read the whole bucket (first call, restart, or too far behind).
    pub full: bool,
}

pub struct ChangeFeed {
    epoch: String,
    log: Mutex<VecDeque<(u64, String)>>,
    seq: watch::Sender<u64>,
    /// The service is stopping: nobody waits any more.
    stopping: watch::Sender<bool>,
}

impl Default for ChangeFeed {
    fn default() -> ChangeFeed {
        let mut b = [0u8; 8];
        getrandom::fill(&mut b).expect("the OS random number generator failed");
        let epoch = b.iter().map(|x| format!("{x:02x}")).collect();
        ChangeFeed { epoch, log: Mutex::default(), seq: watch::Sender::new(0), stopping: watch::Sender::new(false) }
    }
}

impl ChangeFeed {
    /// `app`'s live version or env changed in the bucket.
    pub fn changed(&self, app: &str) {
        let mut log = self.log.lock().unwrap();
        let seq = *self.seq.borrow() + 1;
        if log.len() == KEEP {
            log.pop_front();
        }
        log.push_back((seq, app.to_string()));
        self.seq.send_replace(seq);
    }

    /// Ends every wait, now and from now on, so open requests don't keep the
    /// service from stopping.
    pub fn stop(&self) {
        self.stopping.send_replace(true);
    }

    /// Returns when the service is stopping.
    pub async fn stopped(&self) {
        let _ = self.stopping.subscribe().wait_for(|s| *s).await;
    }

    /// The changes after `after`, waiting up to `wait` for one if there are
    /// none yet.
    pub async fn wait(&self, epoch: Option<&str>, after: Option<u64>, wait: Duration) -> Changes {
        let mut rx = self.seq.subscribe();
        if let Some(c) = self.since(epoch, after) {
            return c;
        }
        tokio::select! {
            _ = tokio::time::timeout(wait, rx.changed()) => {}
            _ = self.stopped() => {}
        }
        self.since(epoch, after).unwrap_or_else(|| self.answer(after.unwrap_or(0), Vec::new(), false))
    }

    /// An answer now, or None if there's nothing new for this node.
    fn since(&self, epoch: Option<&str>, after: Option<u64>) -> Option<Changes> {
        let log = self.log.lock().unwrap();
        let seq = *self.seq.borrow();
        let full = || Some(self.answer(seq, Vec::new(), true));
        let Some(after) = after.filter(|_| epoch == Some(self.epoch.as_str())) else { return full() };
        if after > seq {
            return full();
        }
        // The log no longer reaches back to `after`: something was missed.
        if log.front().is_some_and(|(first, _)| *first > after + 1) {
            return full();
        }
        let mut apps: Vec<String> = log.iter().filter(|(s, _)| *s > after).map(|(_, a)| a.clone()).collect();
        if apps.is_empty() {
            return None;
        }
        apps.sort();
        apps.dedup();
        Some(self.answer(seq, apps, false))
    }

    fn answer(&self, seq: u64, apps: Vec<String>, full: bool) -> Changes {
        Changes { epoch: self.epoch.clone(), seq, apps, full }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NO_WAIT: Duration = Duration::ZERO;

    #[tokio::test]
    async fn tells_what_changed_and_when_to_reread() {
        let f = ChangeFeed::default();
        let first = f.wait(None, None, NO_WAIT).await;
        assert!(first.full, "the first look reads everything");
        let e = first.epoch.clone();
        let quiet = f.wait(Some(&e), Some(0), Duration::from_millis(20)).await;
        assert_eq!((quiet.full, quiet.apps.len(), quiet.seq), (false, 0, 0), "nothing new: waits, then empty");

        f.changed("shop");
        f.changed("chat");
        f.changed("shop");
        let c = f.wait(Some(&e), Some(0), NO_WAIT).await;
        assert_eq!((c.apps, c.seq, c.full), (vec!["chat".to_string(), "shop".to_string()], 3, false));
        assert_eq!(f.wait(Some(&e), Some(2), NO_WAIT).await.apps, ["shop"]);
        assert!(f.wait(Some("an-old-run"), Some(3), NO_WAIT).await.full, "the service restarted");
        assert!(f.wait(Some(&e), Some(9), NO_WAIT).await.full, "ahead of this run");
    }

    #[tokio::test]
    async fn stopping_ends_every_wait() {
        let f = std::sync::Arc::new(ChangeFeed::default());
        let e = f.wait(None, None, NO_WAIT).await.epoch;
        let long = Duration::from_secs(30);
        let waiter = {
            let (f, e) = (f.clone(), e.clone());
            tokio::spawn(async move { f.wait(Some(&e), Some(0), long).await })
        };
        tokio::task::yield_now().await;
        f.stop();
        let soon = Duration::from_secs(2);
        assert!(tokio::time::timeout(soon, waiter).await.unwrap().unwrap().apps.is_empty());
        assert!(tokio::time::timeout(soon, f.wait(Some(&e), Some(0), long)).await.is_ok(), "also a wait that starts now");
    }

    #[tokio::test]
    async fn a_waiting_node_hears_a_change_at_once() {
        let f = std::sync::Arc::new(ChangeFeed::default());
        let e = f.wait(None, None, NO_WAIT).await.epoch;
        let waiter = {
            let f = f.clone();
            tokio::spawn(async move { f.wait(Some(&e), Some(0), Duration::from_secs(10)).await })
        };
        tokio::time::sleep(Duration::from_millis(30)).await;
        let t0 = std::time::Instant::now();
        f.changed("shop");
        let c = waiter.await.unwrap();
        assert_eq!(c.apps, ["shop"]);
        assert!(t0.elapsed() < Duration::from_secs(1), "not after the full wait");
    }

    #[tokio::test]
    async fn too_far_behind_reads_everything() {
        let f = ChangeFeed::default();
        let e = f.wait(None, None, NO_WAIT).await.epoch;
        for i in 0..(KEEP + 10) {
            f.changed(&format!("app{i}"));
        }
        assert!(f.wait(Some(&e), Some(3), NO_WAIT).await.full);
        assert!(!f.wait(Some(&e), Some(20), NO_WAIT).await.full);
    }
}
