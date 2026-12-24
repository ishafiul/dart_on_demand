//! Starts, stops and restarts app processes, and enforces their limits.
//!
//! All of it runs under the app's lock (`App::proc`): a cold start, crash
//! detection, a limit kill, an idle stop, adding or retiring a copy, a move to
//! a new deploy, shutdown. Requests to a running app never take it.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::io::AsyncReadExt;

use super::app::{App, DirGuard, Instance, Procs, Running};
use super::registry::Registry;
use super::scale::Step;
use crate::catalog::{AppSpec, Catalog, Listen, Revision};
use crate::launcher::{LaunchCtx, Launcher};
use crate::platform::Platform;
use crate::telemetry::format::{mb, ms};
use crate::telemetry::log::{log, Event};
use crate::telemetry::procstat::sample;
use crate::upstream::{Pool, Target};

pub struct Supervisor {
    pub launcher: Box<dyn Launcher>,
    pub catalog: Arc<dyn Catalog>,
    /// Storage apps reach on their platform socket.
    pub platform: Arc<Platform>,
    /// Postgres pools apps reach on their sockets.
    pub pg: Arc<crate::pg::Postgres>,
    pub socket_dir: PathBuf,
    pub startup_timeout: Duration,
    pub stop_grace: Duration,
    /// For apps whose settings don't set their own.
    pub idle_timeout: Duration,
    /// All app processes together; over it, idle apps stop early.
    pub apps_memory: Option<u64>,
    /// How long a move to a new version waits for requests in flight.
    pub drain_timeout: Duration,
    pub pool_max_idle: usize,
    /// For apps whose settings don't set their own `max_copies`.
    pub max_copies: usize,
    /// Copies beyond the first, all apps together.
    pub extra_copies: usize,
    /// RUNTIME_APPS_FIREWALL: no app starts until this file holds our pid.
    pub apps_firewall: Option<PathBuf>,
    pub firewall_ready: AtomicBool,
    /// Processes of replaced versions that still work on cron runs. They get
    /// no requests, and stop when the runs are done.
    pub finishing: std::sync::Mutex<Vec<(Arc<App>, Running)>>,
    /// Set by `shutdown`: no app starts again while the node stops.
    pub stopping: AtomicBool,
    /// Paused by an admin in the console: apps are stopped and none starts
    /// until resumed.
    pub paused: AtomicBool,
}

/// Percent of all cores in use above which no copies are added.
const MACHINE_BUSY: f32 = 90.0;

/// An app idle for less than this is never stopped early: its next
/// request is likely on its way.
const EARLY_STOP_MIN_IDLE: Duration = Duration::from_secs(1);

pub enum Ensured {
    /// Entered (counted in flight). `before`: requests already in flight.
    Ready { instance: Arc<Instance>, cold: bool, before: usize },
    /// The app no longer exists.
    Gone,
    /// The node is shutting down and starts nothing.
    Stopping,
    /// An admin paused the node; it starts nothing until resumed.
    Paused,
    Failed(String),
}

impl Supervisor {
    /// Slow path for a request: detect crashed processes, start copy 0 if
    /// needed, and enter it. Concurrent cold requests wait here and share one
    /// start. Durable objects come here too: they always run in copy 0.
    pub async fn ensure_running(&self, app: &App, registry: &Registry) -> Ensured {
        // Checked before and after the lock: shutdown holds it while it drains.
        if self.stopping.load(Ordering::SeqCst) {
            return Ensured::Stopping;
        }
        if self.paused.load(Ordering::SeqCst) {
            return Ensured::Paused;
        }
        let mut guard = app.proc.lock().await;
        if self.stopping.load(Ordering::SeqCst) {
            return Ensured::Stopping;
        }
        if self.paused.load(Ordering::SeqCst) {
            return Ensured::Paused;
        }
        let procs = &mut *guard;
        for k in 0..procs.copies.len() {
            if let Some(r) = procs.copies[k].as_mut() {
                if let Ok(Some(status)) = r.child.try_wait() {
                    let why = format!("{}, restarting", exit_reason(r, status));
                    log(Event::Crash, app.name(), why);
                    Self::crashed(app, procs, k);
                }
            }
        }
        let cold = procs.copies[0].is_none();
        if cold {
            // May download a build: keep it off the async worker threads.
            let (catalog, name) = (self.catalog.clone(), app.name().to_string());
            let loaded = tokio::task::spawn_blocking(move || catalog.load(&name))
                .await
                .unwrap_or_else(|e| Err(format!("catalog: {e}")));
            let spec = match loaded {
                Ok(Some(s)) => s,
                Ok(None) => return Ensured::Gone,
                Err(e) => {
                    log(Event::Crash, app.name(), format!("not started: {e}"));
                    return Ensured::Failed(e);
                }
            };
            let need = app.last_rss.load(Ordering::Relaxed);
            if !self.make_room(registry, Some((app.name(), need))).await {
                if let Some(budget) = self.apps_memory {
                    log(Event::Warn, app.name(), format!("starting over the {} apps memory budget: no app is idle to stop", mb(budget)));
                }
            }
            match self.start(app, 0, spec, "").await {
                Ok(r) => {
                    let i = r.instance.clone();
                    procs.copies[0] = Some(r);
                    app.open(procs, i);
                }
                Err(e) => {
                    log(Event::Crash, app.name(), format!("start failed: {e}"));
                    return Ensured::Failed(e);
                }
            }
        } else if !app.is_open(0) {
            // Closed while the lock was free only by a partial idle close.
            app.open(procs, procs.copies[0].as_ref().unwrap().instance.clone());
        }
        // Enter while holding the lock, so the reaper cannot stop it in between.
        let before = app.enter_locked(0);
        Ensured::Ready { instance: procs.copies[0].as_ref().unwrap().instance.clone(), cold, before }
    }

    /// The private directory for the next process of one copy (its sockets,
    /// home, tmp).
    fn copy_dir(&self, app: &App, k: usize) -> std::path::PathBuf {
        self.socket_dir.join(match (k, app.left.load(Ordering::Relaxed)) {
            (0, 0) => format!("a{}", app.id),
            // A process before it may still be in the other ones.
            (0, n) => format!("a{}n{n}", app.id),
            (k, _) => format!("a{}c{k}", app.id),
        })
    }

    /// Most copies of `spec`'s app.
    pub fn max_copies_for(&self, spec: &AppSpec) -> usize {
        spec.max_copies.unwrap_or(self.max_copies)
    }

    /// How long `spec`'s app may sit idle before it stops.
    pub fn idle_timeout_for(&self, spec: &AppSpec) -> Duration {
        spec.idle_timeout.unwrap_or(self.idle_timeout)
    }

    /// Keeps the apps under their memory budget, with room for `starting`
    /// (its name and the memory it used last time): stops idle apps, least
    /// recently used first, before their timeout. False if they still don't
    /// fit. Locks only apps it can get at once, so two cold starts never wait
    /// on each other.
    async fn make_room(&self, registry: &Registry, starting: Option<(&str, u64)>) -> bool {
        let Some(budget) = self.apps_memory else { return true };
        let need = starting.map_or(0, |(_, n)| n);
        let mut running: Vec<(Arc<App>, u64)> = registry
            .all()
            .into_iter()
            .filter_map(|a| {
                let rss: Vec<u64> = a.instances().iter().filter_map(|i| sample(i.pid)).map(|u| u.rss).collect();
                let total: u64 = rss.iter().sum();
                if let Some(most) = rss.iter().max() {
                    a.last_rss.store(*most, Ordering::Relaxed);
                }
                (!rss.is_empty()).then_some((a, total))
            })
            .collect();
        let mut used: u64 = running.iter().map(|(_, rss)| rss).sum();
        if used + need <= budget {
            return true;
        }
        running.retain(|(a, _)| a.in_flight() == 0 && a.idle_for() >= EARLY_STOP_MIN_IDLE);
        running.sort_by_key(|(a, _)| std::cmp::Reverse(a.idle_for()));
        for (app, rss) in running {
            if used + need <= budget {
                break;
            }
            let Ok(mut guard) = app.proc.try_lock() else { continue };
            if !guard.any() || !app.close_all_if_idle(&guard) {
                continue; // stopped meanwhile, or a request came in
            }
            let idle = app.idle_for().as_secs_f64();
            let why = match starting {
                Some((name, _)) => format!(
                    "idle {idle:.0}s, stopped early to make room for {name}: apps would use {} of their {} memory",
                    mb(used + need),
                    mb(budget)
                ),
                None => format!("idle {idle:.0}s, stopped early: apps use {} of their {} memory", mb(used), mb(budget)),
            };
            self.stop_all(&app, &mut guard, &why).await;
            app.counters.early_stops.fetch_add(1, Ordering::Relaxed);
            used = used.saturating_sub(rss);
        }
        used + need <= budget
    }

    fn crashed(app: &App, procs: &mut Procs, k: usize) {
        app.counters.crashes.fetch_add(1, Ordering::Relaxed);
        app.close(k);
        if let Some(r) = procs.copies[k].take() {
            r.instance.pool.clear();
        }
        app.shrink(procs);
    }

    /// Waits (up to 10 s) for the firewall script to say it blocked what apps
    /// may not reach, for this node process: the rule names the apps' cgroup,
    /// which is new each time the node starts.
    async fn firewall_in_place(&self) -> Result<(), String> {
        let Some(path) = &self.apps_firewall else { return Ok(()) };
        if self.firewall_ready.load(Ordering::Relaxed) {
            return Ok(());
        }
        let me = std::process::id().to_string();
        for _ in 0..100 {
            if std::fs::read_to_string(path).is_ok_and(|s| s.trim() == me) {
                self.firewall_ready.store(true, Ordering::Relaxed);
                log(Event::Info, "-", "apps firewall in place: apps can't reach this machine's own services or the cloud metadata service");
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        Err(format!("the apps firewall isn't in place ({} doesn't hold this node's pid); not starting apps without it", path.display()))
    }

    /// Starts copy `k`. `why` ends its log line.
    async fn start(&self, app: &App, k: usize, spec: AppSpec, why: &str) -> Result<Running, String> {
        self.firewall_in_place().await?;
        // Private directory: a<id>/{s.sock, home/, tmp/}, fresh for each start.
        let dir = self.copy_dir(app, k);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
        let dir_guard = DirGuard(dir.clone());
        let platform = self.platform.serve(app.name(), &spec.kv, &spec.objects, &spec.queues, &dir.join(crate::launcher::PLATFORM_SOCKET))?;
        // Its databases: local sockets, and variables in place of the real URLs.
        let dbs = crate::pg::AppDbs { app: &spec.name, bindings: &spec.postgres, env: &spec.env, network: spec.limits.network };
        let (pg, pg_env) = self.pg.serve(&dbs, &dir)?;
        let t0 = Instant::now();
        // The free port's probe socket is made in the same turn: an app forked
        // while it is open would keep it listening on the port this app gets.
        let turn = crate::launcher::spawn_turn().await;
        let target = match spec.listen {
            Listen::Socket => Target::Unix(dir.join("s.sock")),
            Listen::Port => Target::free_port()?,
        };
        let spawned = self.launcher.spawn(&LaunchCtx { spec: &spec, dir: &dir, target: &target, copy: k, extra: &pg_env })?;
        drop(turn);
        let mut child = spawned.child;
        let spawned_pid = child.id().unwrap_or(0);
        if let Some(out) = child.stdout.take() {
            pipe_logs(app.name().to_string(), out, Event::Out);
        }
        if let Some(err) = child.stderr.take() {
            pipe_logs(app.name().to_string(), err, Event::Err);
        }

        // Ready when the socket or port accepts a connection; keep it as the
        // first spare.
        let port = match &target {
            Target::Tcp(addr) => format!(", port {}", addr.port()),
            Target::Unix(_) => String::new(),
        };
        let pool = Arc::new(Pool::new(target, self.pool_max_idle));
        let deadline = t0 + self.startup_timeout;
        loop {
            if let Ok(Some(status)) = child.try_wait() {
                return Err(format!("exited during startup: {status}"));
            }
            if let Ok(c) = pool.connect().await {
                pool.put(c);
                break;
            }
            if Instant::now() > deadline {
                let _ = child.kill().await;
                return Err(format!("not ready after {:?}", self.startup_timeout));
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        let pid = self.launcher.app_pid(spawned_pid).unwrap_or(spawned_pid);
        app.counters.starts.fetch_add(1, Ordering::Relaxed);
        let version = spec.version.as_deref().map(|v| format!("version {v}, ")).unwrap_or_default();
        log(
            Event::Start,
            app.name(),
            format!("{}{version}pid {pid}{port}, ready in {}{}{why}", copy_note(k), ms(t0.elapsed()), limits_note(&spec)),
        );
        let instance = Arc::new(Instance::new(pid, pool, Arc::new(spec), k, dir));
        Ok(Running { child, instance, cgroup: spawned.cgroup, _platform: platform, _pg: pg, _dir: dir_guard })
    }

    /// SIGTERM, then SIGKILL after the grace period. The app must be closed.
    async fn stop(&self, app: &App, mut r: Running, why: &str) {
        let t0 = Instant::now();
        let pid = r.instance.pid;
        r.instance.pool.clear(); // close our spare connections first
        unsafe { libc::kill(pid as i32, libc::SIGTERM) };
        let how = match tokio::time::timeout(self.stop_grace, r.child.wait()).await {
            Ok(_) => "",
            Err(_) => {
                let _ = r.child.kill().await;
                ", killed: no exit after SIGTERM"
            }
        };
        log(
            Event::Stop,
            app.name(),
            format!(
                "{}pid {pid}, {why}, ran {:.0}s, stopped in {}{how}",
                copy_note(r.instance.copy),
                r.instance.started.elapsed().as_secs_f64(),
                ms(t0.elapsed())
            ),
        );
    }

    /// Takes every copy out of `procs` and stops them, all at once. The app
    /// must be closed.
    async fn stop_all(&self, app: &App, procs: &mut Procs, why: &str) {
        let stops: Vec<_> = procs.copies.iter_mut().filter_map(Option::take).map(|r| self.stop(app, r, why)).collect();
        app.shrink(procs);
        procs.scale.reset();
        futures_util::future::join_all(stops).await;
    }

    /// Every 500ms: notice crashed processes, enforce memory limits the kernel
    /// doesn't, move apps to a new deploy, stop idle processes, and add or
    /// retire copies of busy apps.
    pub async fn reap(&self, registry: &Registry) {
        // The whole machine's CPU: no copies are added while it's all in use.
        let mut sys = sysinfo::System::new();
        loop {
            tokio::time::sleep(Duration::from_millis(500)).await;
            sys.refresh_cpu_usage();
            let machine_cpu = sys.global_cpu_usage();
            for app in registry.all() {
                let Ok(mut guard) = app.proc.try_lock() else { continue }; // starting/stopping
                let procs = &mut *guard;
                if !procs.any() {
                    procs.scale.reset();
                    continue;
                }
                self.check_copies(&app, procs);
                let Some(spec) = procs.running().next().map(|r| r.instance.spec.clone()) else { continue };
                match self.catalog.revision(app.name()) {
                    Revision::Is(v) if spec.version.as_deref() != Some(v.as_str()) => {
                        // New requests wait on the lock, then start the new version.
                        self.drain(&app, procs, false).await;
                        self.leave_crons(&app, procs, &v);
                        self.stop_all(&app, procs, &format!("replaced by version {v}")).await;
                        continue;
                    }
                    Revision::Missing => {
                        self.drain(&app, procs, true).await;
                        self.stop_all(&app, procs, "removed").await;
                        registry.forget(&app);
                        self.pg.forget(app.name());
                        continue;
                    }
                    _ => {}
                }
                self.stop_idle(&app, procs).await;
                self.scale(&app, procs, registry, &spec, machine_cpu).await;
            }
            self.stop_finished(false).await;
            self.make_room(registry, None).await;
        }
    }

    /// A new version takes over: a process with cron runs is left to finish
    /// them, however long they take (each ends at its job's timeout).
    fn leave_crons(&self, app: &Arc<App>, procs: &mut Procs, version: &str) {
        for k in 0..procs.copies.len() {
            let runs = procs.copies[k].as_ref().map_or(0, |r| r.instance.crons());
            if runs == 0 {
                continue;
            }
            let r = procs.copies[k].take().unwrap();
            log(Event::Info, app.name(), format!("version {version} takes over; pid {} first finishes {runs} cron job(s) or queue batch(es)", r.instance.pid));
            r.instance.pool.clear();
            app.left.fetch_add(1, Ordering::Relaxed);
            self.finishing.lock().unwrap().push((app.clone(), r));
        }
        app.shrink(procs);
    }

    /// Stops processes of replaced versions whose cron runs are done, or
    /// all of them.
    async fn stop_finished(&self, all: bool) {
        let done: Vec<_> = self.finishing.lock().unwrap().extract_if(.., |(_, r)| all || r.instance.crons() == 0).collect();
        futures_util::future::join_all(done.into_iter().map(|(app, r)| async move {
            self.stop(&app, r, "replaced, its cron jobs and queue batches are done").await;
        }))
        .await;
    }

    /// The node stops running apps: replaced versions get up to
    /// `drain_timeout` for their cron runs too.
    async fn finish_crons(&self) {
        let deadline = Instant::now() + self.drain_timeout;
        while self.finishing.lock().unwrap().iter().any(|(_, r)| r.instance.crons() > 0) && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        self.stop_finished(true).await;
    }

    /// Notices crashed copies and kills copies over their memory limit (where
    /// the kernel doesn't).
    fn check_copies(&self, app: &App, procs: &mut Procs) {
        for k in 0..procs.copies.len() {
            let Some(r) = procs.copies[k].as_mut() else { continue };
            if let Ok(Some(status)) = r.child.try_wait() {
                log(Event::Crash, app.name(), exit_reason(r, status));
                Self::crashed(app, procs, k);
                continue;
            }
            if self.launcher.enforces_memory() {
                continue;
            }
            if let (Some(limit), Some(u)) = (r.instance.spec.limits.memory, sample(r.instance.pid)) {
                if u.rss > limit {
                    log(
                        Event::Limit,
                        app.name(),
                        format!(
                            "{}pid {} uses {}, over its {} memory limit: killed (restarts on next request)",
                            copy_note(k),
                            r.instance.pid,
                            mb(u.rss),
                            mb(limit)
                        ),
                    );
                    unsafe { libc::kill(r.instance.pid as i32, libc::SIGKILL) };
                    let _ = r.child.start_kill();
                    app.counters.limit_kills.fetch_add(1, Ordering::Relaxed);
                    Self::crashed(app, procs, k);
                }
            }
        }
    }

    /// Stops copies that finished retiring, and idle copies from the highest
    /// down: a copy stops for being idle only once every copy above it has.
    async fn stop_idle(&self, app: &App, procs: &mut Procs) {
        let mut higher = false;
        for k in (0..procs.copies.len()).rev() {
            let Some(r) = procs.copies[k].as_ref() else { continue };
            let why = if !app.is_open(k) {
                // Retiring: no new requests; it stops once its own are done
                // (open WebSockets included, so they aren't cut off).
                (app.copy_in_flight(k) == 0).then(|| "not needed: the other copies keep up".to_string())
            } else {
                let idle = app.copy_idle_for(k);
                (!higher && idle >= self.idle_timeout_for(&r.instance.spec) && app.close_if_idle(k))
                    .then(|| format!("idle {:.0}s", idle.as_secs_f64()))
            };
            match why {
                Some(why) => {
                    let r = procs.copies[k].take().unwrap();
                    app.shrink(procs);
                    self.stop(app, r, &why).await;
                }
                None => higher = true,
            }
        }
    }

    /// Adds copies while the open ones are busy, retires one when fewer would
    /// do (see `scale`).
    async fn scale(&self, app: &App, procs: &mut Procs, registry: &Registry, spec: &Arc<AppSpec>, machine_cpu: f32) {
        let open: Vec<(usize, u32)> = procs
            .running()
            .map(|r| (r.instance.copy, r.instance.pid))
            .filter(|(k, _)| app.is_open(*k))
            .collect();
        let cpu = open.iter().filter_map(|(_, pid)| Some((*pid, sample(*pid)?.cpu_us))).collect();
        let requests = app.counters.requests.load(Ordering::Relaxed);
        // A copy runs requests on one thread: one core at most, less with a cpu limit.
        let per_copy = spec.limits.cpu.map_or(1.0, |c| c.min(1.0));
        let Some((busy, served)) = procs.scale.observe(Instant::now(), cpu, requests, per_copy) else { return };
        let max = self.max_copies_for(spec);
        match procs.scale.decide(busy, served, open.len(), per_copy, max) {
            Step::Hold => {}
            Step::Grow(n) => {
                let Some(n) = self.may_grow(app, procs, registry, spec, machine_cpu, n) else { return };
                if !app.copies_noted.swap(true, Ordering::Relaxed) {
                    log(
                        Event::Info,
                        app.name(),
                        "busy: running more copies. They don't share memory: keep shared state in kv or durable objects, or set max_copies = 1",
                    );
                }
                let why = format!(", added: {} cop{} used {busy:.1} cores", open.len(), if open.len() == 1 { "y" } else { "ies" });
                for _ in 0..n {
                    if self.stopping.load(Ordering::SeqCst) {
                        return;
                    }
                    let Some(k) = procs.copies.iter().position(Option::is_none) else { return };
                    if !self.make_room(registry, Some((app.name(), app.last_rss.load(Ordering::Relaxed)))).await {
                        log(Event::Warn, app.name(), "busy, but no memory for another copy within the apps memory budget");
                        return;
                    }
                    match self.start(app, k, (**spec).clone(), &why).await {
                        Ok(r) => {
                            let i = r.instance.clone();
                            procs.copies[k] = Some(r);
                            app.open(procs, i);
                        }
                        Err(e) => {
                            log(Event::Crash, app.name(), format!("{}start failed: {e}", copy_note(k)));
                            return;
                        }
                    }
                }
            }
            Step::Shrink => {
                // The highest open copy, never the last one: no new requests
                // from now; `stop_idle` stops it once its requests are done.
                if let Some(&(k, _)) = open.iter().filter(|(k, _)| *k > 0).max_by_key(|(k, _)| *k) {
                    app.close(k);
                }
            }
        }
    }

    /// How many of the `n` copies an app wants may start: none while it
    /// serves its own WebSockets (unless its settings set `max_copies`: a
    /// server holding sockets usually keeps who's connected in memory), while
    /// the machine's CPU is all in use, or past the node's `extra_copies`.
    /// Logs why not, once per reason.
    fn may_grow(&self, app: &App, procs: &mut Procs, registry: &Registry, spec: &AppSpec, machine_cpu: f32, n: usize) -> Option<usize> {
        let extra: usize = registry.all().iter().map(|a| a.instances().len().saturating_sub(1)).sum();
        let left = self.extra_copies.saturating_sub(extra);
        let held = if spec.max_copies.is_none() && app.counters.ws_open.load(Ordering::Relaxed) > 0 {
            Some("busy, but it serves its own WebSockets: staying one copy, since copies don't share who's connected (set max_copies to allow more)")
        } else if machine_cpu >= MACHINE_BUSY {
            Some("busy, but the machine's CPU is all in use: more copies wouldn't help")
        } else if left == 0 {
            Some("busy, but the node runs as many extra copies as it may (RUNTIME_EXTRA_COPIES)")
        } else {
            None
        };
        if let Some(why) = held {
            if procs.scale.held != Some(why) {
                procs.scale.held = Some(why);
                log(Event::Warn, app.name(), why);
            }
            return None;
        }
        procs.scale.held = None;
        Some(n.min(left))
    }

    /// Closes every copy and waits for requests in flight to finish, up to
    /// `drain_timeout`; with `crons`, for cron runs too. Under the app's lock.
    async fn drain(&self, app: &App, procs: &Procs, crons: bool) {
        for r in procs.running() {
            app.close(r.instance.copy);
        }
        let deadline = Instant::now() + self.drain_timeout;
        loop {
            let runs: usize = if crons { procs.running().map(|r| r.instance.crons()).sum() } else { 0 };
            let left = app.in_flight() + runs;
            if left == 0 {
                return;
            }
            if Instant::now() > deadline {
                log(Event::Warn, app.name(), format!("{left} requests still running after {:?}, stopping anyway", self.drain_timeout));
                return;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    }

    /// Pauses the node: no app starts, and every running one finishes its
    /// requests in flight (up to `drain_timeout`) and stops. Its kv and
    /// durable objects stay where they are.
    pub async fn pause(&self, registry: &Registry) {
        self.paused.store(true, Ordering::SeqCst);
        let stops = registry.all().into_iter().map(|app| async move {
            let mut g = app.proc.lock().await;
            if g.any() {
                self.drain(&app, &g, true).await;
                self.stop_all(&app, &mut g, "node paused").await;
            }
        });
        tokio::join!(futures_util::future::join_all(stops), self.finish_crons());
    }

    /// Resumes a paused node: apps start again on their next request.
    pub fn resume(&self) {
        self.paused.store(false, Ordering::SeqCst);
    }

    /// Stops every process. Each app first finishes the requests it has in
    /// flight (up to `drain_timeout`, all apps at once); requests that arrive
    /// meanwhile get 503 instead of starting an app.
    pub async fn shutdown(&self, registry: &Registry) {
        self.stopping.store(true, Ordering::SeqCst);
        let stops = registry.all().into_iter().map(|app| async move {
            let mut g = app.proc.lock().await;
            if g.any() {
                let in_flight = app.in_flight();
                self.drain(&app, &g, true).await;
                let why = match in_flight {
                    0 => "runtime exiting".to_string(),
                    1 => "runtime exiting, finished 1 request first".to_string(),
                    n => format!("runtime exiting, finished {n} requests first"),
                };
                self.stop_all(&app, &mut g, &why).await;
            }
        });
        tokio::join!(futures_util::future::join_all(stops), self.finish_crons());
        let _ = std::fs::remove_dir_all(&self.socket_dir);
    }
}

/// `copy 2, ` in log lines about a copy other than the first.
fn copy_note(k: usize) -> String {
    match k {
        0 => String::new(),
        k => format!("copy {k}, "),
    }
}

/// Why a process exited, including a kernel memory-limit kill.
fn exit_reason(r: &Running, status: std::process::ExitStatus) -> String {
    let oom = r.cgroup.as_ref().map(|g| g.oom_kills()).unwrap_or(0);
    match (oom, r.instance.spec.limits.memory) {
        (n, Some(limit)) if n > 0 => {
            format!("pid {} killed by the kernel: over its {} memory limit", r.instance.pid, mb(limit))
        }
        _ => format!("pid {} exited unexpectedly ({status})", r.instance.pid),
    }
}

/// `, limits mem 512MB cpu 0.5 net off` for the start line.
fn limits_note(spec: &AppSpec) -> String {
    let l = &spec.limits;
    let mut parts = Vec::new();
    if let Some(m) = l.memory {
        parts.push(format!("mem {}", mb(m)));
    }
    if let Some(c) = l.cpu {
        parts.push(format!("cpu {c}"));
    }
    if !l.network {
        parts.push("net off".into());
    }
    if l.subprocess {
        parts.push("subprocess on".into());
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!(", limits {}", parts.join(" "))
    }
}

/// Longer lines of an app's output are logged in pieces of this size: the
/// node holds no more of a line, however long the app makes it.
const MAX_LOG_LINE: usize = 16 << 10;

fn pipe_logs<R: tokio::io::AsyncRead + Unpin + Send + 'static>(app: String, r: R, event: Event) {
    tokio::spawn(read_lines(r, MAX_LOG_LINE, move |line| log(event, &app, line)));
}

/// Calls `each` for every line of `r` until it ends. Bytes that aren't UTF-8
/// become `\u{fffd}`; a line over `max` bytes comes in pieces.
async fn read_lines<R: tokio::io::AsyncRead + Unpin>(mut r: R, max: usize, mut each: impl FnMut(&str)) {
    let mut line: Vec<u8> = Vec::new();
    let mut buf = vec![0u8; 8 << 10];
    let mut give = |line: &mut Vec<u8>| {
        each(&String::from_utf8_lossy(line.strip_suffix(b"\r").unwrap_or(line)));
        line.clear();
    };
    while let Ok(n @ 1..) = r.read(&mut buf).await {
        for part in buf[..n].split_inclusive(|b| *b == b'\n') {
            let ended = part.last() == Some(&b'\n');
            line.extend_from_slice(if ended { &part[..part.len() - 1] } else { part });
            while line.len() > max {
                // Not in the middle of a character.
                let cut = (max.saturating_sub(3)..=max).rev().find(|&i| line[i] & 0xc0 != 0x80).unwrap_or(max);
                let rest = line.split_off(cut);
                give(&mut line);
                line = rest;
            }
            if ended {
                give(&mut line);
            }
        }
    }
    if !line.is_empty() {
        give(&mut line);
    }
}

#[cfg(test)]
mod log_tests {
    use super::read_lines;

    async fn lines(input: &[u8], max: usize) -> Vec<String> {
        let mut out = Vec::new();
        read_lines(input, max, |l| out.push(l.to_string())).await;
        out
    }

    #[tokio::test]
    async fn app_output_in_lines() {
        assert_eq!(lines(b"a\r\n\nb\nlast", 100).await, ["a", "", "b", "last"]);
        // Bad bytes don't end it.
        assert_eq!(lines(b"one\n\xff\xfe\ntwo\n", 100).await, ["one", "\u{fffd}\u{fffd}", "two"]);
        // A long line comes in pieces, characters whole.
        assert_eq!(lines("aé".repeat(3).as_bytes(), 4).await, ["aéa", "éa", "é"]);
        let long = lines(&vec![b'x'; 100_000], 1000).await;
        assert!(long.len() == 100 && long.iter().all(|l| l.len() == 1000));
    }
}
