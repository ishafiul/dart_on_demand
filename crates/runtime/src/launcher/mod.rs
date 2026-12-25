//! How an app's process is started, and how it is confined.
//!
//! The process must serve HTTP/1.1 on the Unix socket in `APP_SOCKET`, or,
//! with `listen = "port"`, on `127.0.0.1:$PORT`; the supervisor waits until it
//! accepts a connection.
//!
//! Every app, on every platform:
//! - gets a clean environment: only `APP_*`, `HOME`, `TMPDIR`, `PATH`,
//!   `RUST_HTTP_LIB` and its own `[env]`, never the runtime's variables;
//! - runs in its own private directory (home + tmp, removed when it stops);
//! - has `open_files` as RLIMIT_NOFILE and no core dumps;
//! - is killed by the supervisor if it goes over `memory` (unless the kernel
//!   enforces it, below).
//!
//! The sandbox adds, by platform ([`Sandbox`]):
//!
//! | | macOS: `sandbox-exec` | Linux: bubblewrap + cgroup v2 |
//! |---|---|---|
//! | files | reads: system, its artifact, the Dart runtime; writes: its directory | only those paths are mounted (read-only), plus its directory |
//! | other apps | can't read their files or connect to their sockets | not visible |
//! | subprocesses | blocked unless `subprocess = true` | blocked unless `subprocess = true` (seccomp); `processes` limit (pids.max) |
//! | kernel | | seccomp: no namespaces, mounts, bpf, io_uring, ptrace, ... |
//! | network | `network = false` blocks outbound | `network = false`: own network namespace |
//! | memory | runtime watchdog | kernel limit (memory.max) |
//! | CPU | not limited | `cpu` (cpu.max) |
//!
//! A microVM launcher (Firecracker) would be another [`Launcher`].

pub mod cgroup;
mod linux;
mod macos;
#[cfg(target_os = "linux")]
pub mod seccomp;

use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};
use std::path::{Path, PathBuf};
use std::process::Stdio;

use tokio::process::{Child, Command};

use crate::catalog::AppSpec;
use crate::config::{Config, SandboxMode};
use crate::upstream::Target;
use store::settings::SUBSTITUTED_ENV;
use store::url::AppUrls;

/// One process start.
pub struct LaunchCtx<'a> {
    pub spec: &'a AppSpec,
    /// The app's private directory (holds the socket, home and tmp).
    pub dir: &'a Path,
    /// Where it must serve: sets `APP_SOCKET` or `PORT`.
    pub target: &'a Target,
    /// Which copy of the app it is (`APP_COPY`): 0, or more while one isn't
    /// enough. An app can run one-per-app work (a timer) only in copy 0.
    pub copy: usize,
    /// More variables the runtime sets (its databases' local URLs). They
    /// replace the app's own of the same name, and `${NAME}` can use them.
    pub extra: &'a BTreeMap<String, String>,
}

pub struct Spawned {
    pub child: Child,
    /// The process's cgroup (Linux), removed when dropped.
    pub cgroup: Option<cgroup::Group>,
}

/// Hold while calling [`Launcher::spawn`], so only one app spawns at a time
/// where that's needed (None elsewhere).
///
/// macOS has no `pipe2`: std makes a spawn's pipes (the app's stdout and
/// stderr, and the one it reads to learn that exec worked) with `pipe` and
/// marks them close-on-exec after. An app forked on another thread in
/// between keeps them through its exec. The first spawn then blocks in that
/// read until the other app exits, holding a worker thread and its app's
/// lock: every request to that app waits, for as long as the other app
/// runs. Seen with 1 app in a few hundred woken at once. Only spawns fork in
/// the node, so one at a time closes the gap for whatever is made during the
/// turn (std sockets have the same gap, see `Target::free_port`). Linux makes
/// pipes and sockets close-on-exec atomically and needs no lock.
pub async fn spawn_turn() -> Option<tokio::sync::MutexGuard<'static, ()>> {
    #[cfg(not(target_os = "linux"))]
    {
        static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
        Some(TURN.lock().await)
    }
    #[cfg(target_os = "linux")]
    {
        None
    }
}

pub trait Launcher: Send + Sync {
    fn spawn(&self, ctx: &LaunchCtx) -> Result<Spawned, String>;
    /// What runs apps and how they are confined, for the log.
    fn describe(&self) -> Vec<String>;
    /// Whether the kernel enforces memory limits (else the supervisor does).
    fn enforces_memory(&self) -> bool;

    /// Whether apps are kept apart from each other (a sandbox).
    fn isolates(&self) -> bool {
        true
    }
    /// The app's own pid, given the spawned one (a sandbox wrapper may run it
    /// as a child). None if it isn't running (yet).
    fn app_pid(&self, spawned: u32) -> Option<u32>;
}

#[derive(Clone, Debug, PartialEq)]
pub enum Sandbox {
    None,
    /// macOS `sandbox-exec` with a generated profile.
    SandboxExec,
    /// Linux bubblewrap, at this path. Inside it the `node`'s own binary
    /// installs a seccomp filter (with `seccomp`), then runs the app.
    Bubblewrap {
        bwrap: PathBuf,
        node: PathBuf,
        seccomp: bool,
        /// It can give a file system a size (0.7 and later).
        sized: bool,
    },
}

/// Starts the name of each of the app's variables until the app itself
/// starts: under its own name, one like `LD_PRELOAD` would load the app's code
/// into bubblewrap, before there is a sandbox.
pub const APP_ENV: &str = "DOD_APP_ENV_";

/// Runs `dartaotruntime <artifact>`, confined as configured.
/// The platform socket's name in an app's directory (`DOD_PLATFORM_SOCKET`).
pub const PLATFORM_SOCKET: &str = "p.sock";
/// Where the app serves its durable objects (`DOD_OBJECT_SOCKET`); the app
/// listens on it, the node connects.
pub const OBJECT_SOCKET: &str = "o.sock";

pub struct DartAot {
    pub aot_runtime: PathBuf,
    /// The rust_http native library the apps load (readable in the sandbox).
    pub rust_http_lib: Option<PathBuf>,
    pub sandbox: Sandbox,
    pub cgroups: Option<cgroup::Cgroups>,
    /// Warnings found while choosing the sandbox, shown in the banner.
    pub notes: Vec<String>,
    /// Each app's public address, for `APP_URL`: RUNTIME_PUBLIC_URL, or
    /// what the deploy service says now (an apps domain set in the console).
    pub public_url: Arc<RwLock<AppUrls>>,
}

impl DartAot {
    /// Picks the sandbox for this platform per `RUNTIME_SANDBOX`.
    pub fn new(cfg: &Config) -> Result<DartAot, String> {
        let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        let aot_runtime = canon(&cfg.aot_runtime);
        let rust_http_lib = std::env::var_os("RUST_HTTP_LIB").map(|p| canon(Path::new(&p)));
        let mut notes = Vec::new();
        let (sandbox, cgroups) = match cfg.sandbox {
            SandboxMode::None => (Sandbox::None, None),
            mode => {
                let found = detect(cfg, &mut notes);
                if mode == SandboxMode::Required && found.0 == Sandbox::None {
                    return Err(format!("RUNTIME_SANDBOX=required, but no sandbox is available: {}", notes.join("; ")));
                }
                found
            }
        };
        Ok(DartAot { aot_runtime, rust_http_lib, sandbox, cgroups, notes, public_url: Arc::new(RwLock::new(cfg.public_url.clone())) })
    }

    /// The environment an app gets: nothing inherited.
    fn env(&self, ctx: &LaunchCtx) -> BTreeMap<String, String> {
        let mut env = ctx.spec.env.clone();
        let urls = self.public_url.read().unwrap().clone();
        let addr = match &ctx.spec.main_domain {
            Some(d) => urls.for_domain(d),
            None => urls.for_app(&ctx.spec.name),
        };
        let mut runtime: BTreeMap<String, String> = BTreeMap::from([
            ("APP_NAME".into(), ctx.spec.name.clone()),
            ("APP_URL".into(), addr.url),
            ("APP_HOST".into(), addr.host),
            ("APP_PUBLIC_PORT".into(), addr.port.to_string()),
            ("APP_SCHEME".into(), addr.scheme),
            ("APP_COPY".into(), ctx.copy.to_string()),
        ]);
        runtime.extend(ctx.extra.iter().map(|(k, v)| (k.clone(), v.clone())));
        match ctx.target {
            Target::Unix(socket) => runtime.insert("APP_SOCKET".into(), socket.display().to_string()),
            Target::Tcp(addr) => runtime.insert("PORT".into(), addr.port().to_string()),
        };
        // Frameworks read these from their own variables
        // (SERVERPOD_API_SERVER_PORT = "${PORT}" in the settings).
        for v in env.values_mut().filter(|v| v.contains("${")) {
            for k in SUBSTITUTED_ENV.iter().copied().chain(ctx.extra.keys().map(String::as_str)) {
                if let Some(value) = runtime.get(k) {
                    *v = v.replace(&format!("${{{k}}}"), value);
                }
            }
        }
        env.extend(runtime);
        let mut set = |k: &str, v: &Path| {
            env.insert(k.to_string(), v.display().to_string());
        };
        set("HOME", &ctx.dir.join("home"));
        set("DOD_PLATFORM_SOCKET", &ctx.dir.join(PLATFORM_SOCKET));
        set("DOD_OBJECT_SOCKET", &ctx.dir.join(OBJECT_SOCKET));
        let sized = matches!(self.sandbox, Sandbox::Bubblewrap { sized: true, .. }) && ctx.spec.limits.disk.is_some();
        set("TMPDIR", &ctx.dir.join(if sized { "home/tmp" } else { "tmp" }));
        if let Some(lib) = &self.rust_http_lib {
            set("RUST_HTTP_LIB", lib);
        }
        env.insert("PATH".into(), "/usr/bin:/bin".into());
        for k in ["TZ", "LANG"] {
            if let Ok(v) = std::env::var(k) {
                env.entry(k.into()).or_insert(v);
            }
        }
        env
    }

    /// Paths the app must be able to read.
    fn read_paths(&self, spec: &AppSpec) -> Vec<PathBuf> {
        // The whole Dart SDK (dart-sdk/, not just bin/): rust_http's library
        // loader lists dart-sdk/lib even when RUST_HTTP_LIB is set, and fails
        // if it may not.
        let bin = self.aot_runtime.parent().unwrap_or(&self.aot_runtime);
        let sdk = if bin.file_name().is_some_and(|n| n == "bin") { bin.parent().unwrap_or(bin) } else { bin };
        let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        // With native libraries, the folder with the snapshot in bin/ and the
        // libraries in lib/.
        let own = spec.root.as_deref().map_or_else(|| canon(&spec.artifact), canon);
        let mut v = vec![own, sdk.to_path_buf()];
        v.extend(self.rust_http_lib.clone());
        v
    }
}

impl Launcher for DartAot {
    fn spawn(&self, ctx: &LaunchCtx) -> Result<Spawned, String> {
        for sub in ["home", "tmp"] {
            std::fs::create_dir_all(ctx.dir.join(sub)).map_err(|e| format!("create app dir: {e}"))?;
        }
        let limits = &ctx.spec.limits;
        let artifact = std::fs::canonicalize(&ctx.spec.artifact).unwrap_or_else(|_| ctx.spec.artifact.clone());
        let mut cmd = match &self.sandbox {
            Sandbox::None => Command::new(&self.aot_runtime),
            Sandbox::SandboxExec => {
                let profile = macos::profile(ctx.dir, &self.read_paths(ctx.spec), limits);
                let mut c = Command::new("/usr/bin/sandbox-exec");
                c.arg("-p").arg(profile).arg(&self.aot_runtime);
                c
            }
            Sandbox::Bubblewrap { bwrap, node, sized, .. } => {
                let mut reads = self.read_paths(ctx.spec);
                reads.push(node.clone());
                let mut c = Command::new(bwrap);
                c.args(linux::bwrap_args(ctx.dir, &reads, limits, *sized)).arg("--");
                #[cfg(target_os = "linux")]
                {
                    c.arg(node).arg(seccomp::CONFINE_ARG);
                    if !matches!(self.sandbox, Sandbox::Bubblewrap { seccomp: true, .. }) {
                        c.arg(seccomp::NO_FILTER_ARG);
                    }
                    if limits.subprocess {
                        c.arg(seccomp::SUBPROCESS_ARG);
                    }
                    c.arg("--");
                }
                c.arg(&self.aot_runtime);
                c
            }
        };
        let mut env = self.env(ctx);
        if matches!(self.sandbox, Sandbox::Bubblewrap { .. }) {
            env = env.into_iter().map(|(k, v)| (format!("{APP_ENV}{k}"), v)).collect();
        }
        cmd.arg(&artifact)
            .args(&ctx.spec.args)
            .env_clear()
            .envs(env)
            .current_dir(ctx.dir.join("home"))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        let group = match &self.cgroups {
            Some(cg) => Some(cg.create(&ctx.spec.name, ctx.dir, limits)?),
            None => None,
        };
        let procs_fd = group.as_ref().map(|g| g.procs_fd()).transpose()?;
        let nofile = limits.open_files;
        // SAFETY: runs in the forked child before exec; only async-signal-safe
        // calls (setrlimit, getpid, write).
        unsafe {
            cmd.pre_exec(move || {
                let none = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
                libc::setrlimit(libc::RLIMIT_CORE, &none);
                if let Some(n) = nofile {
                    let r = libc::rlimit { rlim_cur: n as libc::rlim_t, rlim_max: n as libc::rlim_t };
                    if libc::setrlimit(libc::RLIMIT_NOFILE, &r) != 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                }
                if let Some(fd) = procs_fd {
                    // Join the app's cgroup before exec, so the app and all
                    // its children are limited from the first instruction.
                    let mut buf = [0u8; 20];
                    let mut n = libc::getpid() as u64;
                    let mut i = buf.len();
                    loop {
                        i -= 1;
                        buf[i] = b'0' + (n % 10) as u8;
                        n /= 10;
                        if n == 0 {
                            break;
                        }
                    }
                    let len = buf.len() - i;
                    if libc::write(fd, buf[i..].as_ptr().cast(), len) != len as isize {
                        return Err(std::io::Error::last_os_error());
                    }
                }
                Ok(())
            });
        }
        let child = cmd.spawn().map_err(|e| format!("spawn failed: {e}"));
        if let Some(fd) = procs_fd {
            unsafe { libc::close(fd) };
        }
        Ok(Spawned { child: child?, cgroup: group })
    }

    fn describe(&self) -> Vec<String> {
        let mut v = vec![format!("runtime  {}", self.aot_runtime.display())];
        v.push(format!("app urls {} (RUNTIME_PUBLIC_URL)", self.public_url.read().unwrap().pattern()));
        if let Some(lib) = &self.rust_http_lib {
            v.push(format!("rust_http {}", lib.display()));
        }
        v.push(match (&self.sandbox, &self.cgroups) {
            (Sandbox::None, None) => "sandbox  none (apps run as this user; RUNTIME_SANDBOX=none)".into(),
            (Sandbox::SandboxExec, _) => {
                "sandbox  sandbox-exec: files, other apps, subprocesses, network; memory by watchdog, cpu not limited".into()
            }
            (Sandbox::Bubblewrap { seccomp, .. }, Some(cg)) => format!(
                "sandbox  bubblewrap + cgroups ({}){}: files, processes, network, memory, cpu",
                cg.root().display(),
                if *seccomp { " + seccomp" } else { "" }
            ),
            (Sandbox::Bubblewrap { seccomp, .. }, None) => format!(
                "sandbox  bubblewrap{}: files, network; memory by watchdog, cpu not limited",
                if *seccomp { " + seccomp" } else { "" }
            ),
            (Sandbox::None, Some(cg)) => format!("sandbox  cgroups only ({}): memory, cpu, processes", cg.root().display()),
        });
        v.extend(self.notes.iter().map(|n| format!("note     {n}")));
        v
    }

    fn enforces_memory(&self) -> bool {
        self.cgroups.is_some()
    }

    fn isolates(&self) -> bool {
        !matches!(self.sandbox, Sandbox::None)
    }

    fn app_pid(&self, spawned: u32) -> Option<u32> {
        match self.sandbox {
            // bwrap -> bwrap (pid 1 of the namespace) -> dartaotruntime
            Sandbox::Bubblewrap { .. } => linux::find_descendant(spawned, &self.aot_runtime),
            // sandbox-exec execs the runtime in place
            _ => Some(spawned),
        }
    }
}

/// The best sandbox this machine offers.
fn detect(cfg: &Config, notes: &mut Vec<String>) -> (Sandbox, Option<cgroup::Cgroups>) {
    if cfg!(target_os = "macos") {
        if Path::new("/usr/bin/sandbox-exec").exists() {
            return (Sandbox::SandboxExec, None);
        }
        notes.push("/usr/bin/sandbox-exec not found".into());
        return (Sandbox::None, None);
    }
    if cfg!(target_os = "linux") {
        let bwrap = which("bwrap");
        if bwrap.is_none() {
            notes.push("bubblewrap (bwrap) not found; install it to confine files and network".into());
        }
        let cgroups = match cgroup::Cgroups::setup(cfg.cgroup_root.clone(), &cfg.net_apps) {
            Ok(c) => Some(c),
            Err(e) => {
                notes.push(format!("cgroup limits unavailable ({e}); memory by watchdog, cpu not limited"));
                None
            }
        };
        if !cfg.seccomp {
            notes.push("no seccomp filter (RUNTIME_SECCOMP=false): apps can run programs they write, and reach more of the kernel".into());
        }
        let node = std::env::current_exe().and_then(std::fs::canonicalize);
        if let Err(e) = &node {
            notes.push(format!("no sandbox: can't find the node's own binary ({e})"));
        }
        let sandbox = match (bwrap, node) {
            (Some(bwrap), Ok(node)) => {
                let help = std::process::Command::new(&bwrap).arg("--help").output();
                let sized = help.is_ok_and(|o| [o.stdout, o.stderr].iter().any(|t| String::from_utf8_lossy(t).contains("--size ")));
                if !sized {
                    notes.push("this bubblewrap can't limit the size of an app's files (0.7 can): one over its disk limit is killed instead".into());
                }
                Sandbox::Bubblewrap { bwrap, node, seccomp: cfg.seccomp, sized }
            }
            _ => Sandbox::None,
        };
        return (sandbox, cgroups);
    }
    notes.push("no sandbox for this OS".into());
    (Sandbox::None, None)
}

fn which(bin: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|d| d.join(bin)).find(|p| p.is_file())
}
