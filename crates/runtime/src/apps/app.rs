//! One app: its running instance, its gate, and its counters.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use arc_swap::ArcSwapOption;
use tokio::process::Child;
use tokio::sync::Mutex;

use super::gate::Gate;
use crate::catalog::AppSpec;
use crate::launcher::cgroup;
use crate::upstream::Pool;

/// A running process of an app: what a request needs to reach it.
pub struct Instance {
    /// The app's own process (inside any sandbox wrapper).
    pub pid: u32,
    pub started: Instant,
    pub pool: Arc<Pool>,
    /// The spec it was started with (limits, env).
    pub spec: Arc<AppSpec>,
}

/// The process handle, owned by the supervisor under the app's lock. Dropping
/// it kills the process, removes its cgroup and then its private directory
/// (fields drop in this order).
pub struct Running {
    pub child: Child,
    pub instance: Arc<Instance>,
    pub cgroup: Option<cgroup::Group>,
    /// Its platform socket (kv), served while it runs.
    pub(crate) _platform: crate::platform::Serving,
    pub(crate) _dir: DirGuard,
}

/// Removes an app process's private directory when dropped.
pub struct DirGuard(pub PathBuf);

impl Drop for DirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(Default)]
pub struct Counters {
    pub requests: AtomicU64,
    pub starts: AtomicU64,
    pub crashes: AtomicU64,
    /// Killed for going over a limit.
    pub limit_kills: AtomicU64,
    /// Requests that reached the process. Used to tell whether a request ran
    /// alone; only counted when requests are logged with CPU and memory.
    pub started_reqs: AtomicU64,
    /// Stopped before its idle timeout to free memory for other apps.
    pub early_stops: AtomicU64,
    /// WebSockets the app serves itself, open now.
    pub ws_open: AtomicU64,
}

pub struct App {
    name: String,
    /// Unique per node; names the app's private directory (`a<id>`), so paths
    /// stay short (Unix socket paths are limited to ~104 bytes).
    pub id: u64,
    /// Held across startup and shutdown, so concurrent cold requests share
    /// one start, and requests during shutdown wait for a fresh process.
    pub(crate) proc: Mutex<Option<Running>>,
    gate: Gate,
    /// The running instance; set whenever the gate is open. Lock-free to read.
    instance: ArcSwapOption<Instance>,
    last_done_ms: AtomicU64,
    /// Its artifact was removed; connections that cached this App look again.
    removed: AtomicBool,
    /// Resident memory when last seen running, in bytes (0: never seen): what
    /// a cold start is expected to need.
    pub last_rss: AtomicU64,
    pub counters: Counters,
}

/// Milliseconds since the node started, cheap to keep in an atomic.
pub fn now_ms() -> u64 {
    static T0: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    T0.get_or_init(Instant::now).elapsed().as_millis() as u64
}

impl App {
    pub fn new(name: String, id: u64) -> App {
        App {
            name,
            id,
            proc: Mutex::new(None),
            gate: Gate::new(),
            instance: ArcSwapOption::empty(),
            last_done_ms: AtomicU64::new(now_ms()),
            removed: AtomicBool::new(false),
            last_rss: AtomicU64::new(0),
            counters: Counters::default(),
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Fast path: enter the running instance without any lock. Returns it and
    /// how many requests were already in flight.
    pub fn try_enter(&self) -> Option<(Arc<Instance>, usize)> {
        let before = self.gate.try_enter()?;
        match self.instance.load_full() {
            Some(i) => Some((i, before)),
            None => {
                self.gate.leave();
                None
            }
        }
    }

    /// Under the app's lock, with the process running.
    pub(crate) fn enter_locked(&self) -> usize {
        self.gate.enter()
    }

    pub fn leave(&self) {
        self.last_done_ms.store(now_ms(), Ordering::Relaxed);
        self.gate.leave();
    }

    /// After a start, under the app's lock.
    pub(crate) fn open(&self, i: Arc<Instance>) {
        self.instance.store(Some(i));
        self.gate.open();
    }

    /// Crash, limit kill or shutdown, under the app's lock: no new fast-path
    /// requests.
    pub(crate) fn close(&self) {
        self.gate.close();
        self.instance.store(None);
    }

    /// Idle stop, under the app's lock: closes only if nothing is in flight.
    pub(crate) fn close_if_idle(&self) -> bool {
        let ok = self.gate.close_if_idle();
        if ok {
            self.instance.store(None);
        }
        ok
    }

    pub fn instance(&self) -> Option<Arc<Instance>> {
        self.instance.load_full()
    }

    pub fn in_flight(&self) -> usize {
        self.gate.in_flight()
    }

    pub fn idle_for(&self) -> Duration {
        Duration::from_millis(now_ms().saturating_sub(self.last_done_ms.load(Ordering::Relaxed)))
    }

    pub fn mark_removed(&self) {
        self.removed.store(true, Ordering::Relaxed);
    }

    pub fn is_removed(&self) -> bool {
        self.removed.load(Ordering::Relaxed)
    }
}
