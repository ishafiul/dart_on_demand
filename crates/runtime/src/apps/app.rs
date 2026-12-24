//! One app: its copies (each a process with its own gate), and its counters.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use arc_swap::ArcSwapOption;
use tokio::process::Child;
use tokio::sync::Mutex;

use super::gate::Gate;
use super::scale::Scale;
use crate::catalog::AppSpec;
use crate::launcher::cgroup;
use crate::upstream::Pool;
pub use store::settings::MAX_COPIES;

/// A running process of an app: what a request needs to reach it.
pub struct Instance {
    /// The app's own process (inside any sandbox wrapper).
    pub pid: u32,
    pub started: Instant,
    pub pool: Arc<Pool>,
    /// The spec it was started with (limits, env).
    pub spec: Arc<AppSpec>,
    /// Which copy of the app it is: 0, or more when one copy was too busy.
    pub copy: usize,
    /// Its private directory: its sockets, home and tmp.
    pub dir: PathBuf,
    /// `[[cron]]` runs and `[[queue]]` batches it works on. Counted here and not at the gate, so a
    /// deploy doesn't wait for a long one: see `Supervisor::finishing`.
    crons: AtomicUsize,
}

impl Instance {
    pub fn new(pid: u32, pool: Arc<Pool>, spec: Arc<AppSpec>, copy: usize, dir: PathBuf) -> Instance {
        Instance { pid, started: Instant::now(), pool, spec, copy, dir, crons: AtomicUsize::new(0) }
    }

    pub fn crons(&self) -> usize {
        self.crons.load(Ordering::SeqCst)
    }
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
    /// Its Postgres sockets, served while it runs.
    pub(crate) _pg: crate::pg::Serving,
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
    /// When a request was last measured (`now_ms`): at most one per
    /// `MEASURE_EVERY_MS`, since measuring costs syscalls (4 file reads on Linux).
    pub measured_at: AtomicU64,
    /// Stopped before its idle timeout to free memory for other apps.
    pub early_stops: AtomicU64,
    /// WebSockets the app serves itself, open now.
    pub ws_open: AtomicU64,
    /// Requests answered 503 because every copy had `max_in_flight`.
    pub shed: AtomicU64,
}

/// One copy's lock-free state: its gate, its running instance, and when its
/// last request ended.
struct Slot {
    gate: Gate,
    /// Set whenever the gate is open. Lock-free to read.
    instance: ArcSwapOption<Instance>,
    last_done_ms: AtomicU64,
    /// WebSockets it serves itself, open now: counted in flight (so it stays
    /// up), but not against `max_in_flight`.
    sockets: AtomicUsize,
}

/// The processes of an app, one per copy, under the app's lock.
pub(crate) struct Procs {
    /// `MAX_COPIES` entries; copy 0 is the one durable objects reach.
    pub copies: Vec<Option<Running>>,
    pub scale: Scale,
}

impl Procs {
    fn new() -> Procs {
        Procs { copies: (0..MAX_COPIES).map(|_| None).collect(), scale: Scale::default() }
    }

    /// Copies with a process (open, or closed and finishing requests).
    pub fn running(&self) -> impl Iterator<Item = &Running> {
        self.copies.iter().flatten()
    }

    pub fn any(&self) -> bool {
        self.copies.iter().any(Option::is_some)
    }

    /// One past the highest copy with a process.
    fn width(&self) -> usize {
        self.copies.iter().rposition(Option::is_some).map_or(0, |k| k + 1)
    }
}

pub struct App {
    name: String,
    /// Unique per node; names the app's private directories (`a<id>`, or
    /// `a<id>n<n>` after a process was left to finish cron runs, and
    /// `a<id>c<copy>` for more copies), so paths stay short (Unix socket
    /// paths are limited to ~104 bytes).
    pub id: u64,
    /// Held across startup and shutdown, so concurrent cold requests share
    /// one start, and requests during shutdown wait for a fresh process.
    pub(crate) proc: Mutex<Procs>,
    /// How many processes were left to finish their cron runs when a new
    /// version took over: the next one needs a directory of its own.
    pub(crate) left: AtomicU64,
    slots: Box<[Slot]>,
    /// One past the highest copy that may be open, so one copy costs one slot
    /// to check. Changed under the lock.
    width: AtomicUsize,
    last_done_ms: AtomicU64,
    /// Its artifact was removed; connections that cached this App look again.
    removed: AtomicBool,
    /// The log said that copies don't share memory (once per app).
    pub(crate) copies_noted: AtomicBool,
    /// Resident memory of one copy when last seen running, in bytes (0: never
    /// seen): what a start is expected to need.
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
            proc: Mutex::new(Procs::new()),
            left: AtomicU64::new(0),
            slots: (0..MAX_COPIES)
                .map(|_| Slot {
                    gate: Gate::new(),
                    instance: ArcSwapOption::empty(),
                    last_done_ms: AtomicU64::new(now_ms()),
                    sockets: AtomicUsize::new(0),
                })
                .collect(),
            width: AtomicUsize::new(0),
            last_done_ms: AtomicU64::new(now_ms()),
            removed: AtomicBool::new(false),
            copies_noted: AtomicBool::new(false),
            last_rss: AtomicU64::new(0),
            counters: Counters::default(),
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Fast path: enter a running copy without any lock, the one with the
    /// fewest requests in flight (the lowest on a tie, so extra copies go
    /// quiet first when load drops). Returns it and how many requests it
    /// already had.
    pub fn try_enter(&self) -> Option<(Arc<Instance>, usize)> {
        let width = self.width.load(Ordering::Acquire);
        if width <= 1 {
            return self.try_enter_copy(0);
        }
        // The copy picked can close in between (it was retired or stopped):
        // look once more before the slow path, which waits on the app's lock.
        self.try_enter_least(width).or_else(|| self.try_enter_least(self.width.load(Ordering::Acquire)))
    }

    fn try_enter_least(&self, width: usize) -> Option<(Arc<Instance>, usize)> {
        let mut best: Option<(usize, usize)> = None;
        for (k, s) in self.slots[..width].iter().enumerate() {
            if let Some(n) = s.gate.open_in_flight() {
                if best.is_none_or(|(_, b)| n < b) {
                    best = Some((k, n));
                    if n == 0 {
                        break;
                    }
                }
            }
        }
        self.try_enter_copy(best?.0)
    }

    /// Enters copy `k` if it is open.
    pub fn try_enter_copy(&self, k: usize) -> Option<(Arc<Instance>, usize)> {
        let s = &self.slots[k];
        let before = s.gate.try_enter()?;
        match s.instance.load_full() {
            Some(i) => Some((i, before)),
            None => {
                self.leave(k);
                None
            }
        }
    }

    /// Under the app's lock, with copy `k` running.
    pub(crate) fn enter_locked(&self, k: usize) -> usize {
        self.slots[k].gate.enter()
    }

    pub fn leave(&self, k: usize) {
        let now = now_ms();
        self.last_done_ms.store(now, Ordering::Relaxed);
        self.slots[k].last_done_ms.store(now, Ordering::Relaxed);
        self.slots[k].gate.leave();
    }

    /// Turns a request that entered copy 0 (`i`) into a cron run.
    pub fn cron_started(&self, i: &Instance) {
        i.crons.fetch_add(1, Ordering::SeqCst); // before leaving: never seen idle
        self.leave(i.copy);
    }

    pub fn cron_done(&self, i: &Instance) {
        let now = now_ms();
        self.last_done_ms.store(now, Ordering::Relaxed);
        self.slots[i.copy].last_done_ms.store(now, Ordering::Relaxed);
        i.crons.fetch_sub(1, Ordering::SeqCst);
    }

    /// Cron runs in copy `k`, if it's open.
    fn crons_in(&self, k: usize) -> usize {
        self.slots[k].instance.load().as_ref().map_or(0, |i| i.crons())
    }

    /// After a start, under the app's lock.
    pub(crate) fn open(&self, procs: &Procs, i: Arc<Instance>) {
        let k = i.copy;
        self.width.store(procs.width().max(k + 1), Ordering::Release);
        self.slots[k].last_done_ms.store(now_ms(), Ordering::Relaxed);
        self.slots[k].instance.store(Some(i));
        self.slots[k].gate.open();
    }

    /// Crash, limit kill, retiring a copy, a deploy or shutdown, under the
    /// app's lock: no new fast-path requests for copy `k`.
    pub(crate) fn close(&self, k: usize) {
        self.slots[k].gate.close();
        self.slots[k].instance.store(None);
    }

    /// Idle stop, under the app's lock: closes only if nothing is in flight.
    pub(crate) fn close_if_idle(&self, k: usize) -> bool {
        if !self.slots[k].gate.close_if_idle() {
            return false;
        }
        // Closed, so no run can start: any there is counted by now.
        if self.crons_in(k) > 0 {
            self.slots[k].gate.open();
            return false;
        }
        self.slots[k].instance.store(None);
        true
    }

    /// Closes every copy if none has a request in flight; else leaves them all
    /// open. Under the app's lock.
    pub(crate) fn close_all_if_idle(&self, procs: &Procs) -> bool {
        let mut closed = Vec::new();
        for r in procs.running() {
            let k = r.instance.copy;
            let was_open = self.is_open(k);
            let idle = if was_open { self.close_if_idle(k) } else { self.copy_in_flight(k) == 0 };
            if !idle {
                for i in closed {
                    self.open(procs, i);
                }
                return false;
            }
            if was_open {
                closed.push(r.instance.clone());
            }
        }
        true
    }

    /// After a process left `procs`, under the app's lock.
    pub(crate) fn shrink(&self, procs: &Procs) {
        self.width.store(procs.width(), Ordering::Release);
    }

    pub fn is_open(&self, k: usize) -> bool {
        self.slots[k].gate.is_open()
    }

    /// The running copies' instances (open ones).
    pub fn instances(&self) -> Vec<Arc<Instance>> {
        let width = self.width.load(Ordering::Acquire);
        self.slots[..width].iter().filter_map(|s| s.instance.load_full()).collect()
    }

    /// The first open copy's instance.
    pub fn instance(&self) -> Option<Arc<Instance>> {
        let width = self.width.load(Ordering::Acquire);
        self.slots[..width].iter().find_map(|s| s.instance.load_full())
    }

    /// Requests in flight in all copies, and cron runs in open ones.
    pub fn in_flight(&self) -> usize {
        let width = self.width.load(Ordering::Acquire);
        self.slots[..width].iter().enumerate().map(|(k, s)| s.gate.in_flight() + self.crons_in(k)).sum()
    }

    pub fn copy_in_flight(&self, k: usize) -> usize {
        self.slots[k].gate.in_flight() + self.crons_in(k)
    }

    /// A WebSocket the app serves itself opened (`true`) or closed in copy `k`.
    pub fn socket(&self, k: usize, open: bool) {
        let (s, c) = (&self.slots[k].sockets, &self.counters.ws_open);
        if open {
            s.fetch_add(1, Ordering::Relaxed);
            c.fetch_add(1, Ordering::Relaxed);
        } else {
            s.fetch_sub(1, Ordering::Relaxed);
            c.fetch_sub(1, Ordering::Relaxed);
        }
    }

    /// Of `in_flight` in copy `k`, how many are requests (not WebSockets).
    pub fn requests_of(&self, k: usize, in_flight: usize) -> usize {
        in_flight.saturating_sub(self.slots[k].sockets.load(Ordering::Relaxed))
    }

    /// Since a request to any copy last ended.
    pub fn idle_for(&self) -> Duration {
        Duration::from_millis(now_ms().saturating_sub(self.last_done_ms.load(Ordering::Relaxed)))
    }

    /// Since a request to copy `k` last ended (or it started).
    pub fn copy_idle_for(&self, k: usize) -> Duration {
        Duration::from_millis(now_ms().saturating_sub(self.slots[k].last_done_ms.load(Ordering::Relaxed)))
    }

    pub fn mark_removed(&self) {
        self.removed.store(true, Ordering::Relaxed);
    }

    pub fn is_removed(&self) -> bool {
        self.removed.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::upstream::Target;

    #[test]
    fn a_cron_run_keeps_the_app_up_but_holds_no_deploy() {
        let app = App::new("shop".into(), 1);
        let spec = AppSpec {
            name: "shop".into(),
            artifact: PathBuf::new(),
            root: None,
            limits: Default::default(),
            env: Default::default(),
            listen: store::settings::Listen::Socket,
            args: vec![],
            version: None,
            idle_timeout: None,
            max_copies: None,
            max_in_flight: None,
            kv: vec![],
            objects: vec![],
            queues: vec![],
            postgres: vec![],
        };
        let pool = Arc::new(Pool::new(Target::Unix("s".into()), 1));
        let i = Arc::new(Instance::new(1, pool, Arc::new(spec), 0, PathBuf::new()));
        app.open(&Procs::new(), i);
        let (i, _) = app.try_enter_copy(0).unwrap();
        app.cron_started(&i);
        assert_eq!(app.in_flight(), 1);
        assert!(!app.close_if_idle(0));
        assert!(app.is_open(0), "still takes requests");
        // A deploy: closed, with no request to wait for.
        app.close(0);
        assert_eq!((app.in_flight(), i.crons()), (0, 1));
        app.cron_done(&i);
        assert_eq!(i.crons(), 0);
    }
}
