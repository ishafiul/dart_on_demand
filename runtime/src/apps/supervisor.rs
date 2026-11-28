//! Starts, stops and restarts app processes, and enforces their limits.
//!
//! All of it runs under the app's lock (`App::proc`): a cold start, crash
//! detection, a limit kill, an idle stop, shutdown. Requests to a running app
//! never take it.

use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::io::{AsyncBufReadExt, BufReader};

use super::app::{App, DirGuard, Instance, Running};
use super::registry::Registry;
use crate::catalog::{AppSpec, Catalog};
use crate::launcher::{LaunchCtx, Launcher};
use crate::telemetry::format::{mb, ms};
use crate::telemetry::log::{log, Event};
use crate::telemetry::procstat::sample;
use crate::upstream::Pool;

pub struct Supervisor {
    pub launcher: Box<dyn Launcher>,
    pub catalog: Arc<dyn Catalog>,
    pub socket_dir: PathBuf,
    pub startup_timeout: Duration,
    pub stop_grace: Duration,
    pub idle_timeout: Duration,
    pub pool_max_idle: usize,
}

pub enum Ensured {
    /// Entered (counted in flight). `before`: requests already in flight.
    Ready { instance: Arc<Instance>, cold: bool, before: usize },
    /// The app no longer exists.
    Gone,
    Failed(String),
}

impl Supervisor {
    /// Slow path for a request: detect a crashed process, start one if needed,
    /// and enter it. Concurrent cold requests wait here and share one start.
    pub async fn ensure_running(&self, app: &App) -> Ensured {
        let mut guard = app.proc.lock().await;
        if let Some(r) = guard.as_mut() {
            if let Ok(Some(status)) = r.child.try_wait() {
                log(Event::Crash, app.name(), format!("{}, restarting", exit_reason(r, status)));
                Self::crashed(app, &mut guard);
            }
        }
        let cold = guard.is_none();
        if cold {
            let spec = match self.catalog.load(app.name()) {
                Ok(Some(s)) => s,
                Ok(None) => return Ensured::Gone,
                Err(e) => {
                    log(Event::Crash, app.name(), format!("not started: {e}"));
                    return Ensured::Failed(e);
                }
            };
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

    fn crashed(app: &App, guard: &mut Option<Running>) {
        app.counters.crashes.fetch_add(1, Ordering::Relaxed);
        app.close();
        if let Some(r) = guard.take() {
            r.instance.pool.clear();
        }
    }

    async fn start(&self, app: &App, spec: AppSpec) -> Result<Running, String> {
        // Private directory: a<id>/{s.sock, home/, tmp/}, fresh for each start.
        let dir = self.socket_dir.join(format!("a{}", app.id));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
        let dir_guard = DirGuard(dir.clone());
        let socket = dir.join("s.sock");
        let t0 = Instant::now();
        let spawned = self.launcher.spawn(&LaunchCtx { spec: &spec, dir: &dir, socket: &socket })?;
        let mut child = spawned.child;
        let spawned_pid = child.id().unwrap_or(0);
        if let Some(out) = child.stdout.take() {
            pipe_logs(app.name().to_string(), out, Event::Out);
        }
        if let Some(err) = child.stderr.take() {
            pipe_logs(app.name().to_string(), err, Event::Err);
        }

        // Ready when the socket accepts a connection; keep it as the first spare.
        let pool = Arc::new(Pool::new(socket, self.pool_max_idle));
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
        log(Event::Start, app.name(), format!("pid {pid}, ready in {}{}", ms(t0.elapsed()), limits_note(&spec)));
        let instance = Arc::new(Instance { pid, started: Instant::now(), pool, spec: Arc::new(spec) });
        Ok(Running { child, instance, cgroup: spawned.cgroup, _dir: dir_guard })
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
    /// doesn't, and stop idle processes.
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
                let idle = app.idle_for();
                if idle >= self.idle_timeout && app.close_if_idle() {
                    let r = guard.take().unwrap();
                    self.stop(&app, r, &format!("idle {:.0}s", idle.as_secs_f64())).await;
                }
            }
        }
    }

    /// Stops every process (waits for requests holding an app's lock).
    pub async fn shutdown(&self, registry: &Registry) {
        for app in registry.all() {
            let mut g = app.proc.lock().await;
            if let Some(r) = g.take() {
                app.close();
                self.stop(&app, r, "runtime exiting").await;
            }
        }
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
