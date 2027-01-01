//! One app: its copies (each a process with its own gate), and its counters.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use arc_swap::ArcSwapOption;
use tokio::process::Child;
use tokio::sync::Mutex;

use super::crashes::Crashes;
use super::gate::Gate;
use super::rate::{Pace, Rate};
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
    /// Requests in flight, and whether it takes more. Its own, not its copy's:
    /// after a deploy a replaced process still has its requests to finish,
    /// while the new one takes new ones.
    gate: Gate,
    /// `[[cron]]` runs and `[[queue]]` batches it works on. Counted here and
    /// not at the gate: these may take longer than requests get when the
    /// process is replaced (see `Supervisor::finishing`).
    crons: AtomicUsize,
    /// When its last request ended (or it started).
    last_done_ms: AtomicU64,
    /// WebSockets it serves itself, open now: counted in flight (so it stays
    /// up), but not against `max_in_flight`.
    sockets: AtomicUsize,
    /// When its files were last counted (`now_ms`).
    pub(crate) disk_at: AtomicU64,
}

impl Instance {
    /// Takes no requests until `App::open`.
    pub fn new(pid: u32, pool: Arc<Pool>, spec: Arc<AppSpec>, copy: usize, dir: PathBuf) -> Instance {
        Instance {
            pid,
            started: Instant::now(),
            pool,
            spec,
            copy,
            dir,
            gate: Gate::new(),
            crons: AtomicUsize::new(0),
            last_done_ms: AtomicU64::new(now_ms()),
            sockets: AtomicUsize::new(0),
            disk_at: AtomicU64::new(now_ms()),
        }
    }

    pub fn is_open(&self) -> bool {
        self.gate.is_open()
    }

    /// Crash, limit kill, retiring a copy, a deploy or shutdown, under the
    /// app's lock: no new requests.
    pub(crate) fn close(&self) {
        self.gate.close();
    }

    /// Idle stop, under the app's lock: closes only if nothing is in flight.
    pub(crate) fn close_if_idle(&self) -> bool {
        if !self.gate.close_if_idle() {
            return false;
        }
        // Closed, so no run can start: any there is counted by now.
        if self.crons() > 0 {
            self.gate.open();
            return false;
        }
        true
    }

    /// Requests in flight, without cron runs.
    pub fn requests(&self) -> usize {
        self.gate.in_flight()
    }

    /// Requests in flight and cron runs.
    pub fn in_flight(&self) -> usize {
        self.requests() + self.crons()
    }

    /// Of `in_flight`, how many are requests (not WebSockets).
    pub fn requests_of(&self, in_flight: usize) -> usize {
        in_flight.saturating_sub(self.sockets.load(Ordering::Relaxed))
    }

    /// Since a request to it last ended (or it started).
    pub fn idle_for(&self) -> Duration {
        Duration::from_millis(now_ms().saturating_sub(self.last_done_ms.load(Ordering::Relaxed)))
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

/// An app's CPU on this node, looked at every tick of the reaper.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Work {
    /// Cores its copies used since the look before.
    pub cpu: f64,
    /// Cores one copy can use.
    pub per_copy: f64,
    /// Copies it could have here now.
    pub copies_most: usize,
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

/// The processes of an app, one per copy, under the app's lock.
pub(crate) struct Procs {
    /// `MAX_COPIES` entries; copy 0 is the one durable objects reach.
    pub copies: Vec<Option<Running>>,
    pub scale: Scale,
    /// The version that last didn't start in place of the running one.
    pub failed: Option<Failed>,
}

/// A new version that didn't start: the one before keeps running meanwhile.
pub(crate) struct Failed {
    pub version: String,
    pub tries: u32,
    pub retry_at: Instant,
}

impl Procs {
    fn new() -> Procs {
        Procs { copies: (0..MAX_COPIES).map(|_| None).collect(), scale: Scale::default(), failed: None }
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
    /// `a<id>n<n>` for later processes), so paths stay short (Unix socket
    /// paths are limited to ~104 bytes).
    pub id: u64,
    /// Held across startup and shutdown, so concurrent cold requests share
    /// one start, and requests during shutdown wait for a fresh process.
    pub(crate) proc: Mutex<Procs>,
    /// How many processes were started. Each has a directory of its own: one
    /// from before may still be finishing in the others.
    pub(crate) dirs: AtomicU64,
    /// Each copy's process, set while it's in `Procs`. Lock-free to read; its
    /// gate says whether it takes requests.
    slots: Box<[ArcSwapOption<Instance>]>,
    /// The durable objects working on a request now, by binding and id: in
    /// which process (its pid), and on how many. See `claim`.
    objects: std::sync::Mutex<HashMap<String, (u32, usize)>>,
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
    /// How much it uses of what it could here, for a node that shares
    /// requests between machines.
    pub work: std::sync::Mutex<Work>,
    /// Its crashes in a row. Never held for long.
    pub crashed: std::sync::Mutex<Crashes>,
    /// Its `[rate_limit]` counts.
    pub rate: Rate,
    /// Its `bandwidth` count.
    pub pace: Pace,
}

/// Milliseconds since the node started, cheap to keep in an atomic.
pub fn now_ms() -> u64 {
    now_ns() / 1_000_000
}

/// Nanoseconds since the node started.
pub fn now_ns() -> u64 {
    static T0: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    T0.get_or_init(Instant::now).elapsed().as_nanos() as u64
}

impl App {
    pub fn new(name: String, id: u64) -> App {
        App {
            name,
            id,
            proc: Mutex::new(Procs::new()),
            dirs: AtomicU64::new(0),
            slots: (0..MAX_COPIES).map(|_| ArcSwapOption::empty()).collect(),
            objects: Default::default(),
            width: AtomicUsize::new(0),
            last_done_ms: AtomicU64::new(now_ms()),
            removed: AtomicBool::new(false),
            copies_noted: AtomicBool::new(false),
            last_rss: AtomicU64::new(0),
            counters: Counters::default(),
            work: Default::default(),
            crashed: Default::default(),
            rate: Rate::default(),
            pace: Pace::default(),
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
            // Replaced by a new version in between: that one is there now.
            return self.try_enter_copy(0).or_else(|| self.try_enter_copy(0));
        }
        // The copy picked can close in between (it was retired or stopped):
        // look once more before the slow path, which waits on the app's lock.
        self.try_enter_least(width).or_else(|| self.try_enter_least(self.width.load(Ordering::Acquire)))
    }

    fn try_enter_least(&self, width: usize) -> Option<(Arc<Instance>, usize)> {
        let mut best: Option<(usize, usize)> = None;
        for (k, s) in self.slots[..width].iter().enumerate() {
            if let Some(n) = s.load().as_ref().and_then(|i| i.gate.open_in_flight()) {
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
        let i = self.slots[k].load();
        let i = i.as_ref()?;
        let before = i.gate.try_enter()?;
        Some((i.clone(), before))
    }

    /// Under the app's lock, with `i` running.
    pub(crate) fn enter_locked(&self, i: &Instance) -> usize {
        i.gate.enter()
    }

    fn done(&self, i: &Instance) {
        let now = now_ms();
        self.last_done_ms.store(now, Ordering::Relaxed);
        i.last_done_ms.store(now, Ordering::Relaxed);
    }

    pub fn leave(&self, i: &Instance) {
        self.done(i);
        i.gate.leave();
    }

    /// Turns a request that entered copy 0 (`i`) into a cron run.
    pub fn cron_started(&self, i: &Instance) {
        i.crons.fetch_add(1, Ordering::SeqCst); // before leaving: never seen idle
        self.leave(i);
    }

    pub fn cron_done(&self, i: &Instance) {
        self.done(i);
        i.crons.fetch_sub(1, Ordering::SeqCst);
    }

    /// A request for the durable object `key` goes to `i`, unless another
    /// process of the app (the version before) still works on one for it:
    /// an object never runs in two processes at once. True: `release` it.
    pub fn claim(&self, key: &str, i: &Instance) -> bool {
        let mut objects = self.objects.lock().unwrap();
        match objects.get_mut(key) {
            Some((pid, n)) if *pid == i.pid => *n += 1,
            Some(_) => return false,
            None => {
                objects.insert(key.to_string(), (i.pid, 1));
            }
        }
        true
    }

    pub fn release(&self, key: &str) {
        let mut objects = self.objects.lock().unwrap();
        if let Some((_, n)) = objects.get_mut(key) {
            *n -= 1;
            if *n == 0 {
                objects.remove(key);
            }
        }
    }

    /// `i` takes requests from now on, as its copy's process: after a start,
    /// under the app's lock. One it replaces is closed after this, so there is
    /// always one to enter.
    pub(crate) fn open(&self, procs: &Procs, i: Arc<Instance>) {
        let k = i.copy;
        i.last_done_ms.store(now_ms(), Ordering::Relaxed);
        i.gate.open();
        self.slots[k].store(Some(i));
        self.width.store(procs.width().max(k + 1), Ordering::Release);
    }

    /// Closes every copy if none has a request in flight; else leaves them all
    /// open. Under the app's lock.
    pub(crate) fn close_all_if_idle(&self, procs: &Procs) -> bool {
        let mut closed = Vec::new();
        for r in procs.running() {
            let i = &r.instance;
            let was_open = i.is_open();
            let idle = if was_open { i.close_if_idle() } else { i.in_flight() == 0 };
            if !idle {
                for i in closed {
                    self.open(procs, i);
                }
                return false;
            }
            if was_open {
                closed.push(i.clone());
            }
        }
        true
    }

    /// After processes left `procs`, under the app's lock.
    pub(crate) fn shrink(&self, procs: &Procs) {
        for (k, p) in procs.copies.iter().enumerate() {
            if p.is_none() {
                self.slots[k].store(None);
            }
        }
        self.width.store(procs.width(), Ordering::Release);
    }

    /// The running copies' instances (open ones).
    pub fn instances(&self) -> Vec<Arc<Instance>> {
        self.all().filter(|i| i.is_open()).collect()
    }

    /// The first open copy's instance.
    pub fn instance(&self) -> Option<Arc<Instance>> {
        self.all().find(|i| i.is_open())
    }

    fn all(&self) -> impl Iterator<Item = Arc<Instance>> + '_ {
        let width = self.width.load(Ordering::Acquire);
        self.slots[..width].iter().filter_map(|s| s.load_full())
    }

    /// Requests in flight and cron runs in all copies (not in processes of
    /// replaced versions).
    pub fn in_flight(&self) -> usize {
        self.all().map(|i| i.in_flight()).sum()
    }

    /// A WebSocket the app serves itself opened (`true`) or closed in `i`.
    pub fn socket(&self, i: &Instance, open: bool) {
        let (s, c) = (&i.sockets, &self.counters.ws_open);
        if open {
            s.fetch_add(1, Ordering::Relaxed);
            c.fetch_add(1, Ordering::Relaxed);
        } else {
            s.fetch_sub(1, Ordering::Relaxed);
            c.fetch_sub(1, Ordering::Relaxed);
        }
    }

    /// Since a request to any copy last ended.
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::upstream::Target;

    fn process(pid: u32) -> Arc<Instance> {
        let spec = AppSpec {
            name: "shop".into(),
            artifact: PathBuf::new(),
            root: None,
            limits: Default::default(),
            env: Default::default(),
            listen: store::settings::Listen::Socket,
            args: vec![],
            main_domain: None,
            version: None,
            idle_timeout: None,
            max_copies: None,
            max_in_flight: None,
            request_timeout: None,
            kv_of: None,
            kv: vec![],
            objects: vec![],
            queues: vec![],
            postgres: vec![],
        };
        let pool = Arc::new(Pool::new(Target::Unix("s".into()), 1));
        Arc::new(Instance::new(pid, pool, Arc::new(spec), 0, PathBuf::new()))
    }

    #[test]
    fn a_cron_run_keeps_the_app_up_but_is_no_request() {
        let app = App::new("shop".into(), 1);
        app.open(&Procs::new(), process(1));
        let (i, _) = app.try_enter_copy(0).unwrap();
        app.cron_started(&i);
        assert_eq!(app.in_flight(), 1);
        assert!(!i.close_if_idle());
        assert!(i.is_open(), "still takes requests");
        assert_eq!((i.requests(), i.crons()), (0, 1));
        app.cron_done(&i);
        assert_eq!(i.in_flight(), 0);
        assert!(i.close_if_idle());
    }

    #[test]
    fn a_new_version_takes_requests_while_the_old_one_finishes_its_own() {
        let app = App::new("shop".into(), 1);
        app.open(&Procs::new(), process(1));
        let (old, _) = app.try_enter().unwrap();
        app.open(&Procs::new(), process(2));
        old.close();
        let (new, before) = app.try_enter().unwrap();
        assert_eq!((new.pid, before), (2, 0), "the old one's request isn't the new one's");
        app.leave(&new);
        assert_eq!((old.in_flight(), new.in_flight()), (1, 0));
        app.leave(&old);
        assert_eq!((old.in_flight(), new.in_flight()), (0, 0));
    }

    #[test]
    fn requests_always_find_a_process_while_versions_change() {
        let app = App::new("shop".into(), 1);
        app.open(&Procs::new(), process(1));
        let stop = AtomicBool::new(false);
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| {
                    while !stop.load(Ordering::Relaxed) {
                        // Two changes during one try would need the slow path.
                        if let Some((i, _)) = app.try_enter() {
                            assert!(i.requests() > 0);
                            app.leave(&i);
                        }
                    }
                });
            }
            let mut old = app.instance().unwrap();
            for pid in 2..2000 {
                let new = process(pid);
                app.open(&Procs::new(), new.clone());
                old.close();
                old = new;
            }
            stop.store(true, Ordering::Relaxed);
        });
        assert_eq!(app.in_flight(), 0);
    }

    #[test]
    fn an_object_runs_in_one_process_at_a_time() {
        let app = App::new("shop".into(), 1);
        let (old, new) = (process(1), process(2));
        assert!(app.claim("ROOM/a", &old) && app.claim("ROOM/a", &old));
        assert!(!app.claim("ROOM/a", &new));
        assert!(app.claim("ROOM/b", &new), "other objects don't wait");
        app.release("ROOM/a");
        assert!(!app.claim("ROOM/a", &new), "one request is left");
        app.release("ROOM/a");
        assert!(app.claim("ROOM/a", &new));
        assert!(!app.claim("ROOM/a", &old), "nor back");
    }
}
