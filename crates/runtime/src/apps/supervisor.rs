//! Starts, stops and restarts app processes, and enforces their limits.
//!
//! All of it runs under the app's lock (`App::proc`): a cold start, crash
//! detection, a limit kill, an idle stop, a move to a new deploy, shutdown.
//! Requests to a running app never take it.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::io::{AsyncBufReadExt, BufReader};

use super::app::{App, DirGuard, Instance, Running};
use super::registry::Registry;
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
    /// Set by `shutdown`: no app starts again while the node stops.
    pub stopping: AtomicBool,
}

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
    Failed(String),
}

impl Supervisor {
    /// Slow path for a request: detect a crashed process, start one if needed,
    /// and enter it. Concurrent cold requests wait here and share one start.
    pub async fn ensure_running(&self, app: &App, registry: &Registry) -> Ensured {
        // Checked before and after the lock: shutdown holds it while it drains.
        if self.stopping.load(Ordering::SeqCst) {
            return Ensured::Stopping;
        }
        let mut guard = app.proc.lock().await;
        if self.stopping.load(Ordering::SeqCst) {
            return Ensured::Stopping;
        }
        if let Some(r) = guard.as_mut() {
            if let Ok(Some(status)) = r.child.try_wait() {
                log(Event::Crash, app.name(), format!("{}, restarting", exit_reason(r, status)));
                Self::crashed(app, &mut guard);
            }
        }
        let cold = guard.is_none();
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
            match self.start(app, spec).await {
                Ok(r) => {
                    app.open(r.instance.clone());
                    *guard = Some(r);
                }
                Err(e) => {
                    log(Event::Crash, app.name(), format!("start failed: {e}"));
                    return Ensured::Failed(e);
                }
            }
        }
        // Enter while holding the lock, so the reaper cannot stop it in between.
        let before = app.enter_locked();
        Ensured::Ready { instance: guard.as_ref().unwrap().instance.clone(), cold, before }
    }

    /// The app's private directory while it runs (its sockets, home, tmp).
    pub fn app_dir(&self, app: &App) -> std::path::PathBuf {
        self.socket_dir.join(format!("a{}", app.id))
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
                let rss = sample(a.instance()?.pid)?.rss;
                a.last_rss.store(rss, Ordering::Relaxed);
                Some((a, rss))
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
            if guard.is_none() || !app.close_if_idle() {
                continue; // stopped meanwhile, or a request came in
            }
            let r = guard.take().unwrap();
            let idle = app.idle_for().as_secs_f64();
            let why = match starting {
                Some((name, _)) => format!(
                    "idle {idle:.0}s, stopped early to make room for {name}: apps would use {} of their {} memory",
                    mb(used + need),
                    mb(budget)
                ),
                None => format!("idle {idle:.0}s, stopped early: apps use {} of their {} memory", mb(used), mb(budget)),
            };
            self.stop(&app, r, &why).await;
            app.counters.early_stops.fetch_add(1, Ordering::Relaxed);
            used = used.saturating_sub(rss);
        }
        used + need <= budget
    }

    fn crashed(app: &App, guard: &mut Option<Running>) {
        app.counters.crashes.fetch_add(1, Ordering::Relaxed);
        app.close();
        if let Some(r) = guard.take() {
            r.instance.pool.clear();
        }
    }

    async fn start(&self, app: &App, spec: AppSpec) -> Result<Running, String> {
        // Private directory: a<id>/{s.sock, home/, tmp/}, fresh for each start.
        let dir = self.app_dir(app);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
        let dir_guard = DirGuard(dir.clone());
        let platform = self.platform.serve(app.name(), &spec.kv, &spec.objects, &dir.join(crate::launcher::PLATFORM_SOCKET))?;
        let target = match spec.listen {
            Listen::Socket => Target::Unix(dir.join("s.sock")),
            Listen::Port => Target::free_port()?,
        };
        let t0 = Instant::now();
        let spawned = self.launcher.spawn(&LaunchCtx { spec: &spec, dir: &dir, target: &target })?;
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
        log(Event::Start, app.name(), format!("{version}pid {pid}{port}, ready in {}{}", ms(t0.elapsed()), limits_note(&spec)));
        let instance = Arc::new(Instance { pid, started: Instant::now(), pool, spec: Arc::new(spec) });
        Ok(Running { child, instance, cgroup: spawned.cgroup, _platform: platform, _dir: dir_guard })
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
                "pid {pid}, {why}, ran {:.0}s, stopped in {}{how}",
                r.instance.started.elapsed().as_secs_f64(),
                ms(t0.elapsed())
            ),
        );
    }

    /// Every 500ms: notice crashed processes, enforce memory limits the kernel
    /// doesn't, move apps to a new deploy, and stop idle processes.
    pub async fn reap(&self, registry: &Registry) {
        loop {
            tokio::time::sleep(Duration::from_millis(500)).await;
            for app in registry.all() {
                let Ok(mut guard) = app.proc.try_lock() else { continue }; // starting/stopping
                let Some(r) = guard.as_mut() else { continue };
                if let Ok(Some(status)) = r.child.try_wait() {
                    log(Event::Crash, app.name(), exit_reason(r, status));
                    Self::crashed(&app, &mut guard);
                    continue;
                }
                if !self.launcher.enforces_memory() {
                    if let (Some(limit), Some(u)) = (r.instance.spec.limits.memory, sample(r.instance.pid)) {
                        if u.rss > limit {
                            log(
                                Event::Limit,
                                app.name(),
                                format!(
                                    "pid {} uses {}, over its {} memory limit: killed (restarts on next request)",
                                    r.instance.pid,
                                    mb(u.rss),
                                    mb(limit)
                                ),
                            );
                            unsafe { libc::kill(r.instance.pid as i32, libc::SIGKILL) };
                            let _ = r.child.start_kill();
                            app.counters.limit_kills.fetch_add(1, Ordering::Relaxed);
                            Self::crashed(&app, &mut guard);
                            continue;
                        }
                    }
                }
                match self.catalog.revision(app.name()) {
                    Revision::Is(v) if r.instance.spec.version.as_deref() != Some(v.as_str()) => {
                        // New requests wait on the lock, then start the new version.
                        let r = guard.take().unwrap();
                        self.drain(&app).await;
                        self.stop(&app, r, &format!("replaced by version {v}")).await;
                        continue;
                    }
                    Revision::Missing => {
                        let r = guard.take().unwrap();
                        self.drain(&app).await;
                        self.stop(&app, r, "removed").await;
                        registry.forget(&app);
                        continue;
                    }
                    _ => {}
                }
                let idle = app.idle_for();
                if idle >= self.idle_timeout_for(&r.instance.spec) && app.close_if_idle() {
                    let r = guard.take().unwrap();
                    self.stop(&app, r, &format!("idle {:.0}s", idle.as_secs_f64())).await;
                }
            }
            self.make_room(registry, None).await;
        }
    }

    /// Closes the gate and waits for requests in flight to finish, up to
    /// `drain_timeout`. Under the app's lock.
    async fn drain(&self, app: &App) {
        app.close();
        let deadline = Instant::now() + self.drain_timeout;
        while app.in_flight() > 0 {
            if Instant::now() > deadline {
                log(Event::Warn, app.name(), format!("{} requests still running after {:?}, stopping anyway", app.in_flight(), self.drain_timeout));
                return;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    }

    /// Stops every process. Each app first finishes the requests it has in
    /// flight (up to `drain_timeout`, all apps at once); requests that arrive
    /// meanwhile get 503 instead of starting an app.
    pub async fn shutdown(&self, registry: &Registry) {
        self.stopping.store(true, Ordering::SeqCst);
        let stops = registry.all().into_iter().map(|app| async move {
            let mut g = app.proc.lock().await;
            if let Some(r) = g.take() {
                let in_flight = app.in_flight();
                self.drain(&app).await;
                let why = match in_flight {
                    0 => "runtime exiting".to_string(),
                    1 => "runtime exiting, finished 1 request first".to_string(),
                    n => format!("runtime exiting, finished {n} requests first"),
                };
                self.stop(&app, r, &why).await;
            }
        });
        futures_util::future::join_all(stops).await;
        let _ = std::fs::remove_dir_all(&self.socket_dir);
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

fn pipe_logs<R: tokio::io::AsyncRead + Unpin + Send + 'static>(app: String, r: R, event: Event) {
    tokio::spawn(async move {
        let mut lines = BufReader::new(r).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            log(event, &app, line);
        }
    });
}
