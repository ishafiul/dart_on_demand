//! The frameworks under test, and a node (the `runtime` binary) started in a
//! throwaway folder with its own apps directory.

use std::fs;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use clap::ValueEnum;
use serde::Serialize;

/// The repository root (this crate lives in crates/bench).
pub fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().expect("repo root")
}

#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Framework {
    /// A plain runtime_sdk handler on rust_http (no framework).
    #[value(name = "rust_http")]
    RustHttp,
    /// A Relic 2 router.
    Relic,
    /// A shelf_router router.
    Shelf,
    /// Serverpod 4 (opens its own port: `listen = "port"`).
    Serverpod,
}


#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Workload {
    /// `Hello, World!` as text.
    Plaintext,
    /// `{"message":"Hello, World!"}`.
    Json,
}

impl Workload {
    pub fn name(self) -> &'static str {
        match self {
            Workload::Plaintext => "plaintext",
            Workload::Json => "json",
        }
    }
}

impl Framework {
    pub fn name(self) -> &'static str {
        match self {
            Framework::RustHttp => "rust_http",
            Framework::Relic => "relic",
            Framework::Shelf => "shelf",
            Framework::Serverpod => "serverpod",
        }
    }

    /// The Dart project, relative to the repo.
    fn project(self) -> &'static str {
        match self {
            Framework::RustHttp => "bench/fixtures/rust_http",
            Framework::Relic => "bench/fixtures/relic",
            Framework::Shelf => "bench/fixtures/shelf",
            Framework::Serverpod => "examples/serverpod_hello/serverpod_hello_server",
        }
    }

    /// The pubspec name, which `dod build` names the snapshot after.
    fn package(self) -> &'static str {
        match self {
            Framework::RustHttp => "bench_rust_http",
            Framework::Relic => "bench_relic",
            Framework::Shelf => "bench_shelf",
            Framework::Serverpod => "serverpod_hello_server",
        }
    }

    /// Serverpod has no plain routes on its API server: its health check
    /// answers `/` with text, and a generated endpoint answers JSON.
    pub fn path(self, w: Workload) -> &'static str {
        match (self, w) {
            (Framework::Serverpod, Workload::Plaintext) => "/",
            (Framework::Serverpod, Workload::Json) => "/greeting/hello?name=World",
            (_, Workload::Plaintext) => "/plaintext",
            (_, Workload::Json) => "/json",
        }
    }

    fn build_dir() -> PathBuf {
        repo().join("bench/build")
    }

    /// Its folder in bench/build/, laid out like an app's: `bin/`, and `lib/`
    /// when it has native libraries.
    fn built(self) -> PathBuf {
        Self::build_dir().join(self.name())
    }

    pub fn aot(self) -> PathBuf {
        self.built().join("bin").join(format!("{}.aot", self.name()))
    }

    /// Its app settings (app.toml), if it has any.
    pub fn settings(self) -> Option<PathBuf> {
        let p = Self::build_dir().join(format!("{}.toml", self.name()));
        p.exists().then_some(p)
    }

    /// `dod build` the project and copy the result to bench/build/.
    pub fn build(self) -> Result<(), String> {
        let root = repo();
        let dod = root.join("target/release/dod");
        if !dod.exists() {
            return Err(format!("{} is missing: run `cargo build --release -p dod`", dod.display()));
        }
        let project = root.join(self.project());
        let status = Command::new(&dod)
            .arg("build")
            .arg(&project)
            .status()
            .map_err(|e| format!("{}: {e}", dod.display()))?;
        if !status.success() {
            return Err(format!("dod build {} failed", self.project()));
        }
        let out = project.join(".dart_tool/dod").join(self.package());
        let _ = fs::remove_dir_all(self.built());
        fs::create_dir_all(self.built().join("bin")).map_err(|e| e.to_string())?;
        let built = out.join("bin").join(format!("{}.aot", self.package()));
        fs::copy(&built, self.aot()).map_err(|e| format!("{}: {e}", built.display()))?;
        // The snapshot looks for its native libraries in `../lib`.
        if out.join("lib").exists() {
            each_file(&out.join("lib"), &self.built().join("lib"), |from, to| fs::copy(from, to).map(|_| ()))?;
        }
        let toml = project.join("app.toml");
        let out = Self::build_dir().join(format!("{}.toml", self.name()));
        if toml.exists() {
            fs::copy(&toml, &out).map_err(|e| e.to_string())?;
        } else {
            let _ = fs::remove_file(out);
        }
        Ok(())
    }
}

/// Puts each file of the folder `from` at the same name in `to`.
fn each_file(from: &Path, to: &Path, put: impl Fn(&Path, &Path) -> std::io::Result<()>) -> Result<(), String> {
    fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    for f in fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))?.flatten() {
        put(&f.path(), &to.join(f.file_name())).map_err(|e| format!("{}: {e}", f.path().display()))?;
    }
    Ok(())
}

pub struct NodeOpts {
    pub port: u16,
    pub req_log: String,
    pub sandbox: String,
    pub max_copies: Option<usize>,
    pub apps_memory: Option<String>,
    pub idle_timeout: Option<f64>,
}

pub struct Node {
    child: Child,
    pub pid: u32,
    pub addr: SocketAddr,
    dir: PathBuf,
    apps: PathBuf,
    log: PathBuf,
}

impl Node {
    /// Starts a node in a new folder outside the repo, so it reads no `.env`
    /// and serves only the apps added with [`Node::add_app`].
    pub fn start(o: &NodeOpts) -> Result<Node, String> {
        let root = repo();
        let bin = root.join("target/release/runtime");
        if !bin.exists() {
            return Err(format!("{} is missing: run ./build.sh", bin.display()));
        }
        let ext = if cfg!(target_os = "macos") { "dylib" } else { "so" };
        let sdk = std::env::var("DART_SDK").map(PathBuf::from).unwrap_or_else(|_| root.join(".cache/dart-sdk"));
        let aot_bin = sdk.join("bin/dartaotruntime");
        let lib = std::env::var("RUST_HTTP_LIB")
            .map(PathBuf::from)
            .unwrap_or_else(|_| root.join(format!(".cache/lib/librust_http.{ext}")));
        for p in [&aot_bin, &lib] {
            if !p.exists() {
                return Err(format!("{} is missing: run ./build.sh", p.display()));
            }
        }

        let dir = std::env::temp_dir().join(format!("dod-bench-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let apps = dir.join("apps");
        fs::create_dir_all(&apps).map_err(|e| format!("{}: {e}", apps.display()))?;
        let log = dir.join("node.log");
        let out = fs::File::create(&log).map_err(|e| e.to_string())?;
        let err = out.try_clone().map_err(|e| e.to_string())?;

        let mut cmd = Command::new(&bin);
        cmd.current_dir(&dir)
            .env("RUNTIME_PORT", o.port.to_string())
            .env("RUNTIME_LISTEN", format!("127.0.0.1:{}", o.port))
            .env("RUNTIME_PUBLIC_URL", format!("http://{{app}}.localhost:{}", o.port))
            .env("RUNTIME_APPS", &apps)
            .env("RUNTIME_DATA", dir.join("data"))
            .env("RUNTIME_CACHE", dir.join("cache"))
            .env("RUNTIME_AOT_BIN", &aot_bin)
            .env("RUST_HTTP_LIB", &lib)
            .env("RUNTIME_REQ_LOG", &o.req_log)
            .env("RUNTIME_SANDBOX", &o.sandbox)
            // Never a bucket or deploy service, whatever this shell has.
            .env("RUNTIME_BUCKET", "")
            .env("RUNTIME_KV_BUCKET", "")
            .env("RUNTIME_API", "")
            .env("RUNTIME_NODE_TOKEN", "")
            .stdin(Stdio::null())
            .stdout(out)
            .stderr(err);
        if let Some(n) = o.max_copies {
            cmd.env("RUNTIME_MAX_COPIES", n.to_string());
        }
        if let Some(m) = &o.apps_memory {
            cmd.env("RUNTIME_APPS_MEMORY", m);
        }
        if let Some(s) = o.idle_timeout {
            cmd.env("RUNTIME_IDLE_TIMEOUT", s.to_string());
        }
        let child = cmd.spawn().map_err(|e| format!("{}: {e}", bin.display()))?;
        let addr: SocketAddr = format!("127.0.0.1:{}", o.port).parse().unwrap();
        let node = Node { pid: child.id(), child, addr, dir, apps, log };

        let t0 = Instant::now();
        while TcpStream::connect_timeout(&addr, Duration::from_millis(100)).is_err() {
            if t0.elapsed() > Duration::from_secs(10) {
                let tail = node.log_tail(20);
                node.stop();
                return Err(format!("the node did not listen on {addr} in 10 s:\n{tail}"));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        Ok(node)
    }

    /// Adds `fw`'s build as app `name`. Its files are hard links, so 1,000 apps
    /// cost no disk and share the libraries' memory.
    pub fn add_app(&self, name: &str, fw: Framework) -> Result<(), String> {
        let src = fw.aot();
        if !src.exists() {
            return Err(format!("{} is missing: run `dod-bench build`", src.display()));
        }
        let link = |from: &Path, to: &Path| match fs::hard_link(from, to) {
            Err(_) if !to.exists() => fs::copy(from, to).map(|_| ()),
            _ => Ok(()),
        };
        // The snapshot goes last: with it, the node sees the app.
        let dst = self.apps.join(name);
        let lib = fw.built().join("lib");
        if lib.exists() {
            let bin = dst.join("bin");
            each_file(&lib, &dst.join("lib"), link)?;
            fs::create_dir_all(&bin).map_err(|e| format!("{}: {e}", bin.display()))?;
            link(&src, &bin.join(format!("{name}.aot"))).map_err(|e| format!("{}: {e}", bin.display()))?;
        } else {
            let aot = self.apps.join(format!("{name}.aot"));
            link(&src, &aot).map_err(|e| format!("{}: {e}", aot.display()))?;
        }
        if let Some(toml) = fw.settings() {
            fs::copy(toml, self.apps.join(format!("{name}.toml"))).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    pub fn log_tail(&self, n: usize) -> String {
        let text = fs::read_to_string(&self.log).unwrap_or_default();
        let lines: Vec<&str> = text.lines().collect();
        lines[lines.len().saturating_sub(n)..].join("\n")
    }

    /// Copies the node's log to `to`, without the per-request lines (a busy
    /// run logs millions). Returns how many request lines were left out.
    pub fn save_log(&self, to: &Path) -> u64 {
        let Ok(f) = fs::File::open(&self.log) else { return 0 };
        let Ok(out) = fs::File::create(to) else { return 0 };
        let mut out = BufWriter::new(out);
        let mut skipped = 0;
        for line in BufReader::new(f).lines().map_while(Result::ok) {
            // "05:17:16  req    hello     200  GET / ...": keep the failures.
            let mut f = line.split_whitespace().skip(1);
            if f.next() == Some("req") && f.nth(1).is_some_and(|status| status.starts_with('2')) {
                skipped += 1;
                continue;
            }
            let _ = writeln!(out, "{line}");
        }
        if skipped > 0 {
            let _ = writeln!(out, "({skipped} request lines left out)");
        }
        skipped
    }

    /// SIGTERM the node, then kill whatever is left of it and its apps.
    pub fn stop(mut self) {
        let leftovers = crate::sample::Probe::new(self.pid).descendants();
        unsafe { libc::kill(self.pid as i32, libc::SIGTERM) };
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_secs(10) {
            if let Ok(Some(_)) = self.child.try_wait() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        for pid in leftovers {
            unsafe { libc::kill(pid.as_u32() as i32, libc::SIGKILL) };
        }
        let _ = fs::remove_dir_all(&self.dir);
    }
}
