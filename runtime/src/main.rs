//! Minimal on-demand runtime for Dart `.aot` snapshots.
//!
//! - `Host: hello.localhost` (or header `x-app: hello`) runs `apps/hello.aot`.
//! - The app is started on first request, shared by concurrent cold requests,
//!   and stopped after an idle period.
//! - Stats (running apps, per-app CPU/RSS, the runtime's own usage, system) are
//!   logged to the console every few seconds.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use bytes::Bytes;
use http_body_util::{combinators::BoxBody, BodyExt, Full};
use hyper::body::{Body, Frame, Incoming};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::net::{TcpListener, UnixStream};
use tokio::process::{Child, Command};
use tokio::sync::Mutex;

type RespBody = BoxBody<Bytes, hyper::Error>;

// ---------------------------------------------------------------- logging
//
// One format for every line:   HH:MM:SS  event  app     message
// Colors only when stdout is a terminal (set NO_COLOR to disable).

fn color_on() -> bool {
    use std::io::IsTerminal;
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none())
}

fn paint(code: &str, s: &str) -> String {
    if color_on() {
        format!("\x1b[{code}m{s}\x1b[0m")
    } else {
        s.to_string()
    }
}

fn now_hms() -> String {
    let t = unsafe { libc::time(std::ptr::null_mut()) };
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&t, &mut tm) };
    format!("{:02}:{:02}:{:02}", tm.tm_hour, tm.tm_min, tm.tm_sec)
}

/// event: info | start | stop | req | out | err | crash | stats
fn log(event: &str, app: &str, msg: impl AsRef<str>) {
    let code = match event {
        "start" => "32",          // green
        "stop" => "33",           // yellow
        "crash" | "err" => "31",  // red
        "stats" => "36",          // cyan
        "out" => "2",             // dim
        _ => "1",                 // bold
    };
    println!(
        "{}  {}  {}  {}",
        paint("2", &now_hms()),
        paint(code, &format!("{event:<5}")),
        paint("1", &format!("{app:<8}")),
        msg.as_ref()
    );
}

/// Continuation line under a log entry (aligned with the message column).
fn log_cont(msg: impl AsRef<str>) {
    println!("{:30}{}", "", msg.as_ref());
}

fn ms(d: Duration) -> String {
    let ms = d.as_secs_f64() * 1000.0;
    if ms < 10.0 {
        format!("{ms:.1}ms")
    } else {
        format!("{ms:.0}ms")
    }
}

// ---------------------------------------------------------------- config

struct Config {
    /// Explicit RUNTIME_LISTEN address, or None for loopback on RUNTIME_PORT (v4 + v6).
    listen: Option<String>,
    port: u16,
    apps_dir: PathBuf,
    socket_dir: PathBuf,
    runtime_bin: PathBuf,
    idle_timeout: Duration,
    startup_timeout: Duration,
    request_timeout: Duration,
    stop_grace: Duration,
    stats_interval: Duration,
}

fn env_secs(name: &str, default: u64) -> Duration {
    Duration::from_secs_f64(
        std::env::var(name)
            .ok()
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or(default as f64),
    )
}

fn find_runtime_bin() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("RUNTIME_AOT_BIN") {
        return Some(PathBuf::from(p));
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|d| d.join("dartaotruntime"))
        .find(|p| p.is_file())
}

impl Config {
    fn from_env() -> Config {
        let runtime_bin = find_runtime_bin().unwrap_or_else(|| {
            eprintln!(
                "runtime: cannot find `dartaotruntime`. Set RUNTIME_AOT_BIN=/path/to/dart-sdk/bin/dartaotruntime"
            );
            std::process::exit(1);
        });
        Config {
            listen: std::env::var("RUNTIME_LISTEN").ok(),
            port: std::env::var("RUNTIME_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(8080),
            apps_dir: std::env::var("RUNTIME_APPS")
                .map(PathBuf::from)
                .unwrap_or_else(|_| PathBuf::from("./apps")),
            // Short path: Unix socket paths are limited to ~104 bytes on macOS.
            socket_dir: PathBuf::from(format!("/tmp/runtime-{}", std::process::id())),
            runtime_bin,
            idle_timeout: env_secs("RUNTIME_IDLE_TIMEOUT", 60),
            startup_timeout: env_secs("RUNTIME_STARTUP_TIMEOUT", 10),
            request_timeout: env_secs("RUNTIME_REQUEST_TIMEOUT", 30),
            stop_grace: env_secs("RUNTIME_STOP_GRACE", 5),
            stats_interval: env_secs("RUNTIME_STATS_INTERVAL", 5),
        }
    }
}

// ---------------------------------------------------------------- apps

struct Running {
    child: Child,
    pid: u32,
    socket: PathBuf,
    started: Instant,
}

struct App {
    name: String,
    aot: PathBuf,
    /// Held across startup and shutdown, so concurrent cold requests share
    /// one start, and requests during shutdown wait for a fresh process.
    proc: Mutex<Option<Running>>,
    active: AtomicUsize,
    last_done: StdMutex<Instant>,
    requests: AtomicU64,
    starts: AtomicU64,
    crashes: AtomicU64,
    /// Requests that reached the process (for detecting overlap).
    started_reqs: AtomicU64,
    /// pid of the current process, readable without the async lock (for stats).
    pid: StdMutex<Option<(u32, Instant)>>,
}

struct State {
    cfg: Config,
    apps: StdMutex<HashMap<String, Arc<App>>>,
    sys: StdMutex<System>,
}

impl State {
    /// (accumulated CPU time in ms, resident memory in bytes) of one process.
    fn sample(&self, pid: u32) -> Option<(u64, u64)> {
        let mut sys = self.sys.lock().unwrap();
        let p = Pid::from_u32(pid);
        let kind = ProcessRefreshKind::nothing().with_cpu().with_memory();
        sys.refresh_processes_specifics(ProcessesToUpdate::Some(&[p]), true, kind);
        sys.process(p).map(|pr| (pr.accumulated_cpu_time(), pr.memory()))
    }
}

/// Logs one `req` line when dropped: after the response body has been fully
/// sent, or right away for errors. Measures the app process's CPU time and
/// memory between request start and end.
struct ReqLog {
    st: Arc<State>,
    t0: Instant,
    method: String,
    path: String,
    app: String,
    status: u16,
    note: String,
    /// Set once the request reached an app process.
    proc: Option<ReqProc>,
}

struct ReqProc {
    app: Arc<App>,
    pid: u32,
    before: Option<(u64, u64)>,
    seq: u64,
    concurrent_at_start: usize,
}

impl Drop for ReqLog {
    fn drop(&mut self) {
        let wall = self.t0.elapsed();
        let status = match self.status {
            200..=399 => self.status.to_string(),
            _ => paint("31", &self.status.to_string()),
        };
        let mut msg = format!("{status}  {} {}  {}", self.method, self.path, ms(wall));
        if let Some(p) = &self.proc {
            let shared = p.concurrent_at_start > 0
                || p.app.started_reqs.load(Ordering::SeqCst) != p.seq
                || p.app.active.load(Ordering::SeqCst) > 1;
            if let (Some((cpu0, mem0)), Some((cpu1, mem1))) = (p.before, self.st.sample(p.pid)) {
                let cpu = cpu1.saturating_sub(cpu0);
                let pct = cpu as f64 / (wall.as_secs_f64() * 1000.0).max(1.0) * 100.0;
                let cpu_s = if cpu == 0 { "<1ms".to_string() } else { format!("{cpu}ms ({pct:.0}%)") };
                let d = mem1 as i64 - mem0 as i64;
                let sign = if d >= 0 { "+" } else { "-" };
                msg += &format!(
                    "  cpu {cpu_s}  mem {} ({sign}{})",
                    mb(mem1),
                    mb(d.unsigned_abs())
                );
                if shared {
                    msg += "  [overlapped other requests: cpu/mem include them]";
                }
            }
        }
        if !self.note.is_empty() {
            msg += &format!("  ({})", self.note);
        }
        log("req", &self.app, msg);
    }
}

fn valid_name(n: &str) -> bool {
    !n.is_empty()
        && n.len() <= 64
        && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Which app does this request want?
/// 1. `x-app: <name>` header
/// 2. first label of Host when it has a subdomain: `hello.localhost:8080` -> `hello`
fn app_name(req: &Request<Incoming>) -> Option<String> {
    if let Some(v) = req.headers().get("x-app").and_then(|v| v.to_str().ok()) {
        return Some(v.trim().to_string());
    }
    let host = req.headers().get(hyper::header::HOST)?.to_str().ok()?;
    let host = host.split(':').next()?;
    let (first, rest) = host.split_once('.')?;
    if rest.is_empty() || first.parse::<u8>().is_ok() {
        return None; // e.g. 127.0.0.1
    }
    Some(first.to_string())
}

impl State {
    fn get_app(&self, name: &str) -> Option<Arc<App>> {
        let aot = self.cfg.apps_dir.join(format!("{name}.aot"));
        let mut apps = self.apps.lock().unwrap();
        if !aot.is_file() {
            return None;
        }
        Some(
            apps.entry(name.to_string())
                .or_insert_with(|| {
                    Arc::new(App {
                        name: name.to_string(),
                        aot,
                        proc: Mutex::new(None),
                        active: AtomicUsize::new(0),
                        last_done: StdMutex::new(Instant::now()),
                        requests: AtomicU64::new(0),
                        starts: AtomicU64::new(0),
                        crashes: AtomicU64::new(0),
                        started_reqs: AtomicU64::new(0),
                        pid: StdMutex::new(None),
                    })
                })
                .clone(),
        )
    }

    fn available(&self) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(&self.cfg.apps_dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let p = e.path();
                (p.extension()? == "aot").then(|| p.file_stem()?.to_str().map(String::from))?
            })
            .collect();
        v.sort();
        v
    }
}

fn pipe_logs<R: tokio::io::AsyncRead + Unpin + Send + 'static>(app: String, pid: u32, r: R, err: bool) {
    tokio::spawn(async move {
        let mut lines = BufReader::new(r).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let _ = pid;
            log(if err { "err" } else { "out" }, &app, line);
        }
    });
}

async fn start_app(st: &State, app: &App) -> Result<Running, String> {
    let socket = st.cfg.socket_dir.join(format!("{}.sock", app.name));
    let _ = std::fs::remove_file(&socket);
    let t0 = Instant::now();
    let mut child = Command::new(&st.cfg.runtime_bin)
        .arg(&app.aot)
        .env("APP_SOCKET", &socket)
        .env("APP_NAME", &app.name)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("spawn failed: {e}"))?;
    let pid = child.id().unwrap_or(0);
    pipe_logs(app.name.clone(), pid, child.stdout.take().unwrap(), false);
    pipe_logs(app.name.clone(), pid, child.stderr.take().unwrap(), true);

    // Ready when the socket accepts a connection.
    let deadline = t0 + st.cfg.startup_timeout;
    loop {
        if let Ok(Some(status)) = child.try_wait() {
            return Err(format!("exited during startup: {status}"));
        }
        if UnixStream::connect(&socket).await.is_ok() {
            break;
        }
        if Instant::now() > deadline {
            let _ = child.kill().await;
            return Err(format!("not ready after {:?}", st.cfg.startup_timeout));
        }
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    app.starts.fetch_add(1, Ordering::Relaxed);
    log("start", &app.name, format!("pid {pid}, ready in {}", ms(t0.elapsed())));
    Ok(Running { child, pid, socket, started: Instant::now() })
}

async fn stop_app(cfg: &Config, app: &App, mut r: Running, why: &str) {
    let t0 = Instant::now();
    unsafe { libc::kill(r.pid as i32, libc::SIGTERM) };
    let how = match tokio::time::timeout(cfg.stop_grace, r.child.wait()).await {
        Ok(_) => "",
        Err(_) => {
            let _ = r.child.kill().await;
            ", killed: no exit after SIGTERM"
        }
    };
    log(
        "stop",
        &app.name,
        format!("pid {}, {why}, ran {:.0}s, stopped in {}{how}", r.pid, r.started.elapsed().as_secs_f64(), ms(t0.elapsed())),
    );
    let _ = std::fs::remove_file(&r.socket);
    *app.pid.lock().unwrap() = None;
}

/// Counts a request as active until its response body is fully sent (or dropped).
struct ActiveGuard(Arc<App>);
impl Drop for ActiveGuard {
    fn drop(&mut self) {
        *self.0.last_done.lock().unwrap() = Instant::now();
        self.0.active.fetch_sub(1, Ordering::SeqCst);
    }
}

struct GuardedBody {
    inner: Incoming,
    // Field order = drop order: log (and measure) first, then mark inactive.
    _log: ReqLog,
    _guard: ActiveGuard,
}
impl Body for GuardedBody {
    type Data = Bytes;
    type Error = hyper::Error;
    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, hyper::Error>>> {
        Pin::new(&mut self.inner).poll_frame(cx)
    }
    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }
    fn size_hint(&self) -> hyper::body::SizeHint {
        self.inner.size_hint()
    }
}

fn text(status: StatusCode, msg: impl Into<String>) -> Response<RespBody> {
    Response::builder()
        .status(status)
        .header("content-type", "text/plain; charset=utf-8")
        .body(Full::new(Bytes::from(msg.into())).map_err(|n| match n {}).boxed())
        .unwrap()
}

async fn handle(st: Arc<State>, req: Request<Incoming>) -> Result<Response<RespBody>, hyper::Error> {
    let mut rl = ReqLog {
        st: st.clone(),
        t0: Instant::now(),
        method: req.method().to_string(),
        path: req.uri().path_and_query().map(|p| p.to_string()).unwrap_or_else(|| "/".into()),
        app: "-".into(),
        status: 0,
        note: String::new(),
        proc: None,
    };
    let (resp, guard) = route(&st, req, &mut rl).await;
    rl.status = resp.status().as_u16();
    Ok(match guard {
        // Success: log when the body finishes.
        Some((guard, inner)) => {
            let (parts, _) = resp.into_parts();
            Response::from_parts(parts, GuardedBody { inner, _log: rl, _guard: guard }.boxed())
        }
        None => resp, // rl drops here and logs now
    })
}

/// Returns the response, the app label for the log, and a short note (e.g. "cold start").
type Streaming = Option<(ActiveGuard, Incoming)>;

trait Note {
    fn note(self, rl: &mut ReqLog, n: &str) -> Self;
}
impl Note for (Response<RespBody>, Streaming) {
    fn note(self, rl: &mut ReqLog, n: &str) -> Self {
        rl.note = n.to_string();
        self
    }
}

async fn route(st: &Arc<State>, req: Request<Incoming>, rl: &mut ReqLog) -> (Response<RespBody>, Streaming) {
    let Some(name) = app_name(&req) else {
        return (text(
            StatusCode::BAD_REQUEST,
            format!(
                "no app selected. Use Host: <app>.localhost or header x-app: <app>\navailable: {:?}\n",
                st.available()
            ),
        ), None).note(rl, "no app selected");
    };
    if !valid_name(&name) {
        return (text(StatusCode::BAD_REQUEST, "invalid app name\n"), None).note(rl, &format!("invalid app name {name:?}"));
    }
    rl.app = name.clone();
    let Some(app) = st.get_app(&name) else {
        return (text(
            StatusCode::NOT_FOUND,
            format!("app '{name}' not found ({}/{name}.aot)\navailable: {:?}\n", st.cfg.apps_dir.display(), st.available()),
        ), None).note(rl, "no such .aot");
    };
    app.requests.fetch_add(1, Ordering::Relaxed);

    // Get (or start) the process, and mark the request active while holding the lock
    // so the idle reaper cannot stop it in between.
    let (socket, cold) = {
        let mut guard = app.proc.lock().await;
        if let Some(r) = guard.as_mut() {
            if let Ok(Some(status)) = r.child.try_wait() {
                log("crash", &app.name, format!("pid {} had exited ({status}), restarting", r.pid));
                app.crashes.fetch_add(1, Ordering::Relaxed);
                *guard = None;
            }
        }
        let cold = guard.is_none();
        if cold {
            match start_app(st, &app).await {
                Ok(r) => {
                    *app.pid.lock().unwrap() = Some((r.pid, r.started));
                    *guard = Some(r);
                }
                Err(e) => {
                    log("crash", &app.name, format!("start failed: {e}"));
                    return (text(StatusCode::BAD_GATEWAY, format!("app '{name}' failed to start: {e}\n")), None)
                        .note(rl, "start failed");
                }
            }
        }
        let concurrent_at_start = app.active.fetch_add(1, Ordering::SeqCst);
        let seq = app.started_reqs.fetch_add(1, Ordering::SeqCst) + 1;
        let r = guard.as_ref().unwrap();
        rl.proc = Some(ReqProc { app: app.clone(), pid: r.pid, before: st.sample(r.pid), seq, concurrent_at_start });
        (r.socket.clone(), cold)
    };
    let active = ActiveGuard(app.clone());

    let result = tokio::time::timeout(st.cfg.request_timeout, forward(&socket, req)).await;
    if cold {
        rl.note = "cold start".into();
    }
    match result {
        Ok(Ok(resp)) => {
            let (parts, body) = resp.into_parts();
            let empty = Full::new(Bytes::new()).map_err(|n| match n {}).boxed();
            (Response::from_parts(parts, empty), Some((active, body)))
        }
        Ok(Err(e)) => {
            drop(active);
            rl.note = e.clone();
            (text(StatusCode::BAD_GATEWAY, format!("app '{name}' error: {e}\n")), None)
        }
        Err(_) => {
            drop(active);
            rl.note = format!("no response within {:?}", st.cfg.request_timeout);
            (text(StatusCode::GATEWAY_TIMEOUT, format!("app '{name}' timed out\n")), None)
        }
    }
}

async fn forward(socket: &Path, req: Request<Incoming>) -> Result<Response<Incoming>, String> {
    let stream = UnixStream::connect(socket).await.map_err(|e| format!("connect: {e}"))?;
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .map_err(|e| format!("handshake: {e}"))?;
    tokio::spawn(async move {
        let _ = conn.await;
    });
    sender.send_request(req).await.map_err(|e| format!("send: {e}"))
}

// ---------------------------------------------------------------- background tasks

async fn reaper(st: Arc<State>) {
    loop {
        tokio::time::sleep(Duration::from_millis(500)).await;
        let apps: Vec<Arc<App>> = st.apps.lock().unwrap().values().cloned().collect();
        for app in apps {
            let Ok(mut guard) = app.proc.try_lock() else { continue }; // starting/stopping
            let Some(r) = guard.as_mut() else { continue };
            if let Ok(Some(status)) = r.child.try_wait() {
                log("crash", &app.name, format!("pid {} exited unexpectedly ({status})", r.pid));
                app.crashes.fetch_add(1, Ordering::Relaxed);
                *guard = None;
                *app.pid.lock().unwrap() = None;
                continue;
            }
            let idle = app.last_done.lock().unwrap().elapsed();
            if app.active.load(Ordering::SeqCst) == 0 && idle >= st.cfg.idle_timeout {
                let r = guard.take().unwrap();
                stop_app(&st.cfg, &app, r, &format!("idle {:.0}s", idle.as_secs_f64())).await;
            }
        }
    }
}

fn mb(bytes: u64) -> String {
    format!("{:.1}MB", bytes as f64 / 1024.0 / 1024.0)
}

fn dur(d: Duration) -> String {
    let s = d.as_secs();
    match s {
        0..=59 => format!("{s}s"),
        60..=3599 => format!("{}m{:02}s", s / 60, s % 60),
        _ => format!("{}h{:02}m", s / 3600, (s % 3600) / 60),
    }
}

/// Every stats interval while any app is running (plus one line when the last
/// app stops). CPU % is per core: 100% = one full core.
async fn stats(st: Arc<State>) {
    let mut sys = System::new();
    let me = Pid::from_u32(std::process::id());
    let kind = ProcessRefreshKind::nothing().with_cpu().with_memory();
    // CPU usage is a delta between two refreshes, so prime it once.
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, kind);
    let mut was_running = false;
    let ncpu = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
    loop {
        tokio::time::sleep(st.cfg.stats_interval).await;
        let mut apps: Vec<Arc<App>> = st.apps.lock().unwrap().values().cloned().collect();
        apps.sort_by(|a, b| a.name.cmp(&b.name));
        let running: Vec<(Arc<App>, u32, Instant)> = apps
            .iter()
            .filter_map(|a| a.pid.lock().unwrap().map(|(p, t)| (a.clone(), p, t)))
            .collect();

        let mut pids = vec![me];
        pids.extend(running.iter().map(|(_, p, _)| Pid::from_u32(*p)));
        sys.refresh_processes_specifics(ProcessesToUpdate::Some(&pids), true, kind);

        if running.is_empty() && !was_running {
            continue; // nothing running and already reported: stay quiet
        }
        was_running = !running.is_empty();

        let usage = |p: u32| {
            sys.process(Pid::from_u32(p)).map(|pr| (pr.cpu_usage(), pr.memory())).unwrap_or_default()
        };
        let (me_cpu, me_mem) = usage(std::process::id());
        let mut rows = Vec::new();
        let (mut cpu, mut mem) = (me_cpu, me_mem);
        for (a, pid, started) in &running {
            let (c, m) = usage(*pid);
            cpu += c;
            mem += m;
            let active = a.active.load(Ordering::SeqCst);
            let state = if active > 0 {
                format!("serving {active}")
            } else {
                let left = st.cfg.idle_timeout.saturating_sub(a.last_done.lock().unwrap().elapsed());
                format!("idle, stops in {}", dur(left))
            };
            let crashes = a.crashes.load(Ordering::Relaxed);
            rows.push(format!(
                "{:<8}  pid {pid:<6}  up {:>6}  cpu {:>6.1}%  mem {:>8}  reqs {:<5}  {state}{}",
                a.name,
                dur(started.elapsed()),
                c,
                mb(m),
                a.requests.load(Ordering::Relaxed),
                if crashes > 0 { format!("  crashes {crashes}") } else { String::new() },
            ));
        }
        log(
            "stats",
            "-",
            format!(
                "{} app{} running | total cpu {:.1}% ({:.1}% of {ncpu} cores) mem {} | runtime cpu {:.1}% mem {}",
                running.len(),
                if running.len() == 1 { "" } else { "s" },
                cpu,
                cpu / ncpu as f32,
                mb(mem),
                me_cpu,
                mb(me_mem),
            ),
        );
        for r in rows {
            log_cont(r);
        }
    }
}

async fn shutdown_all(st: &State) {
    let apps: Vec<Arc<App>> = st.apps.lock().unwrap().values().cloned().collect();
    for app in apps {
        let mut g = app.proc.lock().await;
        if let Some(r) = g.take() {
            stop_app(&st.cfg, &app, r, "runtime exiting").await;
        }
    }
    let _ = std::fs::remove_dir_all(&st.cfg.socket_dir);
}

// ---------------------------------------------------------------- main

fn fatal(msg: String) -> ! {
    eprintln!("runtime: {msg}");
    std::process::exit(1);
}

#[tokio::main]
async fn main() {
    let cfg = Config::from_env();
    std::fs::create_dir_all(&cfg.socket_dir).expect("create socket dir");
    // `*.localhost` resolves to ::1 first, so by default listen on both loopbacks.
    // Otherwise another process on [::1]:port silently answers those requests.
    let mut listeners = Vec::new();
    match &cfg.listen {
        Some(addr) => match TcpListener::bind(addr).await {
            Ok(l) => listeners.push(l),
            Err(e) => fatal(format!("cannot listen on {addr}: {e}")),
        },
        None => {
            for addr in [format!("127.0.0.1:{}", cfg.port), format!("[::1]:{}", cfg.port)] {
                match TcpListener::bind(&addr).await {
                    Ok(l) => listeners.push(l),
                    Err(e) => fatal(format!(
                        "cannot listen on {addr}: {e}\n       another process uses port {}; pick another with RUNTIME_PORT=",
                        cfg.port
                    )),
                }
            }
        }
    }
    let shown = cfg.listen.clone().unwrap_or_else(|| format!("localhost:{}", cfg.port));
    log("info", "-", format!("listening on http://{shown}  (try: curl hello.{shown}/)"));
    log_cont(format!("runtime  {}", cfg.runtime_bin.display()));
    log_cont(format!(
        "timeouts idle {}s, startup {}s, request {}s; stats every {}s",
        cfg.idle_timeout.as_secs_f64(),
        cfg.startup_timeout.as_secs_f64(),
        cfg.request_timeout.as_secs_f64(),
        cfg.stats_interval.as_secs_f64()
    ));
    let st = Arc::new(State { cfg, apps: StdMutex::new(HashMap::new()), sys: StdMutex::new(System::new()) });
    log("info", "-", format!("apps in {}: {}", st.cfg.apps_dir.display(), st.available().join(", ")));

    tokio::spawn(reaper(st.clone()));
    tokio::spawn(stats(st.clone()));

    for listener in listeners {
        let st = st.clone();
        tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else { continue };
                let st = st.clone();
                tokio::spawn(async move {
                    let svc = service_fn(move |req| handle(st.clone(), req));
                    let _ = http1::Builder::new().serve_connection(TokioIo::new(stream), svc).await;
                });
            }
        });
    }

    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).unwrap();
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = term.recv() => {}
    }
    println!();
    log("info", "-", "shutting down");
    shutdown_all(&st).await;
}
