//! An app's settings: what it may use (limits) and its environment.
//!
//! Written as TOML, in `apps/<name>.toml` or passed to `dod deploy
//! --settings`. How much of a limit is enforced depends on the platform; see
//! the runtime's `launcher`.

use std::collections::BTreeMap;
use std::time::Duration;

use serde::Deserialize;

use crate::cron::Schedule;

/// The range an app's own `idle_timeout` may take, in seconds: short enough
/// that one app can't hold a node's memory for long, long enough to matter.
pub const IDLE_TIMEOUT_SECS: std::ops::RangeInclusive<f64> = 5.0..=600.0;

/// The most copies of one app a node runs at once.
pub const MAX_COPIES: usize = 16;
/// Most machines one app may run on at once (`max_nodes`).
pub const MAX_NODES: usize = 64;

/// The range of a `[[postgres]]` binding's `max_connections`: connections
/// one node keeps to that database for the app.
pub const PG_MAX_CONNECTIONS: std::ops::RangeInclusive<usize> = 1..=100;

/// The range of an app's own `max_in_flight`: requests one copy works on at
/// once before the node answers 503.
pub const MAX_IN_FLIGHT: std::ops::RangeInclusive<usize> = 1..=100_000;

/// The range of an app's own `request_timeout`, in seconds.
pub const REQUEST_TIMEOUT_SECS: std::ops::RangeInclusive<f64> = 1.0..=3600.0;

/// The range of a `[[cron]]` job's `timeout`, in seconds.
pub const CRON_TIMEOUT_SECS: std::ops::RangeInclusive<f64> = 1.0..=86_400.0;

/// How long a `[[cron]]` job may take when it doesn't say.
pub const CRON_TIMEOUT: Duration = Duration::from_secs(900);

/// The most `[[cron]]` jobs one app may have.
pub const MAX_CRONS: usize = 100;

/// The most `[[queue]]`s one app may have, and the ranges of their settings.
pub const MAX_QUEUES: usize = 100;
pub const QUEUE_BATCH: std::ops::RangeInclusive<usize> = 1..=100;
pub const QUEUE_WAIT_SECS: std::ops::RangeInclusive<f64> = 0.0..=60.0;
pub const QUEUE_RETRIES: std::ops::RangeInclusive<u32> = 0..=100;
pub const QUEUE_RETRIES_DEFAULT: u32 = 3;
pub const QUEUE_RETRY_DELAY_SECS: std::ops::RangeInclusive<f64> = 0.0..=86_400.0;
pub const QUEUE_CONCURRENCY: std::ops::RangeInclusive<usize> = 1..=20;

/// Environment variables the runtime sets for every app.
pub const RESERVED_ENV: &[&str] = &[
    "APP_SOCKET",
    "PORT",
    "APP_NAME",
    "APP_URL",
    "APP_HOST",
    "APP_PUBLIC_PORT",
    "APP_SCHEME",
    "APP_COPY",
    "HOME",
    "TMPDIR",
    "PATH",
    "RUST_HTTP_LIB",
    "DOD_PLATFORM_SOCKET",
    "DOD_OBJECT_SOCKET",
];

/// Runtime variables a settings value may use as `${NAME}`.
pub const SUBSTITUTED_ENV: &[&str] = &["PORT", "APP_NAME", "APP_URL", "APP_HOST", "APP_PUBLIC_PORT", "APP_SCHEME"];

#[derive(Clone, Debug, PartialEq)]
pub struct Limits {
    /// Resident memory, in bytes.
    pub memory: Option<u64>,
    /// CPU, in cores (0.5 = half of one core).
    pub cpu: Option<f64>,
    /// Open files and sockets.
    pub open_files: Option<u64>,
    /// Processes and threads (Linux).
    pub processes: Option<u64>,
    /// Bytes of files it keeps while it runs.
    pub disk: Option<u64>,
    /// Outbound network (databases, APIs).
    pub network: bool,
    /// Running other programs.
    pub subprocess: bool,
}

impl Default for Limits {
    fn default() -> Self {
        Limits { memory: None, cpu: None, open_files: None, processes: None, disk: None, network: true, subprocess: false }
    }
}

impl Limits {
    /// These defaults, overridden by an app's settings file.
    pub fn with(&self, f: &AppFile) -> Result<Limits, String> {
        if let Some(c) = f.cpu {
            if !(c > 0.0 && c.is_finite()) {
                return Err(format!("cpu must be a positive number of cores, got {c}"));
            }
        }
        Ok(Limits {
            memory: match &f.memory {
                Some(s) => s.bytes()?,
                None => self.memory,
            },
            cpu: f.cpu.or(self.cpu),
            open_files: f.open_files.or(self.open_files),
            processes: f.processes.or(self.processes),
            disk: match &f.disk {
                Some(s) => s.bytes()?,
                None => self.disk,
            },
            network: f.network.unwrap_or(self.network),
            subprocess: f.subprocess.unwrap_or(self.subprocess),
        })
    }
}

/// The most the operator lets any app use, whatever its settings say. None:
/// no maximum.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Maximums {
    pub memory: Option<u64>,
    pub cpu: Option<f64>,
    pub open_files: Option<u64>,
    pub processes: Option<u64>,
    pub disk: Option<u64>,
    /// Bytes a second it sends to visitors, on each node.
    pub bandwidth: Option<u64>,
}

/// The lower of the two, where None is no limit.
pub fn lower<T: PartialOrd + Copy>(limit: Option<T>, max: Option<T>) -> Option<T> {
    match (limit, max) {
        (Some(l), Some(m)) => Some(if l > m { m } else { l }),
        (l, m) => l.or(m),
    }
}

impl Maximums {
    /// From `RUNTIME_MAX_MEMORY`, `RUNTIME_MAX_CPU`, `RUNTIME_MAX_OPEN_FILES`,
    /// `RUNTIME_MAX_PROCESSES`, `RUNTIME_MAX_DISK` and
    /// `RUNTIME_MAX_BANDWIDTH`, read by nodes and the deploy service.
    pub fn from_env() -> Result<Maximums, String> {
        Maximums::read(|name| std::env::var(name).ok())
    }

    fn read(var: impl Fn(&str) -> Option<String>) -> Result<Maximums, String> {
        let var = |name: &str| var(name).map(|v| v.trim().to_string()).filter(|v| !v.is_empty() && v != "none");
        let wrong = |name: &str, v: &str| format!("{name}={v:?} is not a number over 0, or none");
        let count = |name: &str| {
            var(name).map(|v| v.parse::<u64>().ok().filter(|n| *n > 0).ok_or_else(|| wrong(name, &v))).transpose()
        };
        let cpu = "RUNTIME_MAX_CPU";
        let bytes = |name: &str| match var(name) {
            Some(v) => parse_size(&v).map_err(|e| format!("{name}: {e}")),
            None => Ok(None),
        };
        let bandwidth = bytes("RUNTIME_MAX_BANDWIDTH")?;
        check_bandwidth(bandwidth).map_err(|e| format!("RUNTIME_MAX_BANDWIDTH: {e}"))?;
        Ok(Maximums {
            memory: bytes("RUNTIME_MAX_MEMORY")?,
            disk: bytes("RUNTIME_MAX_DISK")?,
            bandwidth,
            cpu: var(cpu)
                .map(|v| v.parse::<f64>().ok().filter(|c| *c > 0.0 && c.is_finite()).ok_or_else(|| wrong(cpu, &v)))
                .transpose()?,
            open_files: count("RUNTIME_MAX_OPEN_FILES")?,
            processes: count("RUNTIME_MAX_PROCESSES")?,
        })
    }

    /// `limits`, none of them over the maximum. For a node: apps deployed
    /// before the maximum was set keep running, with less.
    pub fn hold(&self, limits: &mut Limits) {
        limits.memory = lower(limits.memory, self.memory);
        limits.cpu = lower(limits.cpu, self.cpu);
        limits.open_files = lower(limits.open_files, self.open_files);
        limits.processes = lower(limits.processes, self.processes);
        limits.disk = lower(limits.disk, self.disk);
    }

    /// Refuses settings that ask for more. What they leave out is fine: the
    /// node holds its defaults to the maximum.
    pub fn check(&self, settings: &str) -> Result<(), String> {
        let ours = Limits {
            memory: self.memory,
            cpu: self.cpu,
            open_files: self.open_files,
            processes: self.processes,
            disk: self.disk,
            ..Limits::default()
        };
        let asked = parse_settings(settings, &ours)?;
        let bandwidth = asked.bandwidth;
        let asked = asked.limits;
        let mut held = asked.clone();
        self.hold(&mut held);
        let over = |name: &str, max: String| Err(format!("{name} is more than this server allows an app: at most {max}"));
        if asked.memory != held.memory {
            return over("memory", format!("\"{}\"", size(held.memory.unwrap_or_default())));
        }
        if asked.cpu != held.cpu {
            return over("cpu", held.cpu.unwrap_or_default().to_string());
        }
        if asked.open_files != held.open_files {
            return over("open_files", held.open_files.unwrap_or_default().to_string());
        }
        if asked.processes != held.processes {
            return over("processes", held.processes.unwrap_or_default().to_string());
        }
        if asked.disk != held.disk {
            return over("disk", format!("\"{}\"", size(held.disk.unwrap_or_default())));
        }
        if bandwidth != lower(bandwidth, self.bandwidth) && bandwidth.is_some() {
            return over("bandwidth", format!("\"{}\" a second", size(self.bandwidth.unwrap_or_default())));
        }
        Ok(())
    }
}

/// Less would take minutes for a page.
const MIN_BANDWIDTH: u64 = 10 << 10;

fn check_bandwidth(b: Option<u64>) -> Result<(), String> {
    match b {
        Some(b) if b < MIN_BANDWIDTH => Err(format!("bandwidth must be at least \"10KB\" a second, got {b} bytes")),
        _ => Ok(()),
    }
}

/// `512MB`, as a settings file takes it.
fn size(bytes: u64) -> String {
    match bytes {
        b if b >= 1 << 30 && b % (1 << 30) == 0 => format!("{}GB", b >> 30),
        b if b % (1 << 20) == 0 => format!("{}MB", b >> 20),
        b => b.to_string(),
    }
}

/// How the runtime reaches an app.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Listen {
    /// HTTP on the Unix socket in `APP_SOCKET` (the SDK's `bindApp`): private
    /// to the app, and the fastest.
    #[default]
    Socket,
    /// HTTP on `127.0.0.1:$PORT`, for servers that open their own TCP port
    /// (Serverpod, Dart Frog, plain `dart:io`). Needs no SDK.
    Port,
}

/// A settings file. Every key is optional.
///
/// ```toml
/// memory = "256MB"     # or "none"
/// cpu = 0.5            # cores (Linux cgroups)
/// open_files = 1024
/// processes = 32       # Linux cgroups
/// disk = "200MB"       # files it keeps while it runs (default: the node's, 1 GB)
/// bandwidth = "10MB"   # most it sends to visitors a second, on each node
///                      # (default: no limit; not its own outgoing connections)
/// network = true       # outbound network
/// subprocess = false   # may the app run other programs
/// listen = "socket"    # or "port": the app serves on 127.0.0.1:$PORT
/// args = ["--mode", "production"]   # command-line arguments
/// idle_timeout = 120   # seconds without requests before it stops (5 to 600;
///                      # default: the node's, 20 s)
/// max_copies = 4       # copies the node may run when one is busy (1 to 16;
///                      # default: the node's, half its cores)
/// max_nodes = 3        # machines it may run on at once when it's busy and
///                      # machines share requests (1 to 64; default 1)
/// max_in_flight = 500  # requests one copy works on at once; more get 503
///                      # (default: the node's, 1000; WebSockets don't count)
/// request_timeout = 120 # seconds until its answer has to start, after the
///                      # request arrived (1 to 3600; default: the node's, 30)
/// assets = "public"    # a folder of static files, next to this file: the
///                      # node serves them for GET and HEAD without waking
///                      # the app; other requests go to the app
/// spa = true           # a single-page app: a page the browser asks for that
///                      # no file has gets index.html (default false)
///
/// [[kv]]              # a key-value store the app reaches by this name
/// binding = "CACHE"
///
/// [[postgres]]        # a Postgres database through the node's pool: the
/// binding = "DB"       # real URL is the secret DB (dod env set DB postgres://...);
/// max_connections = 10 # the app gets a local DB URL instead, with no password
///
/// [[durable_objects]] # objects, each with its own storage; the app registers
/// binding = "COUNTERS" # their class: DurableObjects.register('COUNTERS', Counter.new)
///
/// [[cron]]             # runs on a schedule, waking the app: CronJobs.on('cleanup', ...)
/// name = "cleanup"
/// schedule = "0 8 * * MON-FRI"   # UTC
/// path = "/tasks/cleanup"        # optional: POST here instead of the handler
/// timeout = 900        # seconds a run may take (1 to 86400; default 900)
///
/// [[queue]]            # messages handled later: Queue('emails').send(...),
/// name = "emails"      # Queues.on('emails', ...)
/// max_batch = 10       # most messages in a batch (1 to 100; default 10)
/// max_wait = 0         # seconds a message may wait for a fuller batch (0 to 60; default 0)
/// max_retries = 3      # tries after the first (0 to 100; default 3)
/// retry_delay = 30     # seconds before each (default: 4, then doubling, up to an hour)
/// max_concurrency = 1  # batches at once (1 to 20; default 1)
/// timeout = 900        # seconds a batch may take (1 to 86400; default 900)
/// dead_letter = "failed" # another queue, for messages that failed every try
///
/// [log]                # what the node's request log keeps (docs/logs.md)
/// query = false        # no query strings (default true, with secrets hidden)
/// hide = ["email"]     # more query parameters whose values are hidden
/// requests = false     # no requests at all, only totals (default true)
///
/// [rate_limit]         # requests a minute on each node; more get 429
/// visitor = 300        # from one visitor (by address; default: no limit)
/// app = 10000          # from all of them (default: no limit)
///
/// [env]
/// DATABASE_URL = "postgres://..."
/// # "${NAME}" in a value becomes a runtime variable, for servers that read it
/// # from their own: PORT (with listen = "port"), APP_NAME, APP_URL
/// # ("https://shop.dod.run"), APP_HOST, APP_PUBLIC_PORT, APP_SCHEME.
/// SERVERPOD_API_SERVER_PORT = "${PORT}"
/// SERVERPOD_API_SERVER_PUBLIC_HOST = "${APP_HOST}"
/// ```
#[derive(Deserialize, Default, Debug)]
#[serde(deny_unknown_fields)]
pub struct AppFile {
    pub memory: Option<Size>,
    pub cpu: Option<f64>,
    pub open_files: Option<u64>,
    pub processes: Option<u64>,
    pub disk: Option<Size>,
    pub bandwidth: Option<Size>,
    pub network: Option<bool>,
    pub subprocess: Option<bool>,
    pub listen: Option<Listen>,
    pub idle_timeout: Option<f64>,
    pub max_copies: Option<usize>,
    pub max_nodes: Option<usize>,
    pub max_in_flight: Option<usize>,
    pub request_timeout: Option<f64>,
    pub assets: Option<String>,
    pub spa: Option<bool>,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub kv: Vec<KvBinding>,
    #[serde(default)]
    pub durable_objects: Vec<ObjectBinding>,
    #[serde(default)]
    pub postgres: Vec<PostgresBinding>,
    #[serde(default)]
    pub cron: Vec<CronEntry>,
    #[serde(default)]
    pub queue: Vec<QueueEntry>,
    #[serde(default)]
    pub log: LogRules,
    #[serde(default)]
    pub rate_limit: RateLimit,
}

impl AppFile {
    fn request_timeout(&self) -> Result<Option<Duration>, String> {
        match self.request_timeout {
            Some(t) if !REQUEST_TIMEOUT_SECS.contains(&t) => Err(format!(
                "request_timeout must be {} to {} seconds, got {t}",
                REQUEST_TIMEOUT_SECS.start(),
                REQUEST_TIMEOUT_SECS.end()
            )),
            t => Ok(t.map(Duration::from_secs_f64)),
        }
    }

    fn bandwidth(&self) -> Result<Option<u64>, String> {
        let b = self.bandwidth.as_ref().map_or(Ok(None), Size::bytes)?;
        check_bandwidth(b)?;
        Ok(b)
    }
}

/// `[rate_limit]`: requests a minute the app takes on each node; None: no
/// limit. Static files don't count.
#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct RateLimit {
    /// From one visitor.
    pub visitor: Option<u32>,
    /// From all visitors together.
    pub app: Option<u32>,
}

impl RateLimit {
    const MOST: u32 = 10_000_000;

    fn check(&self) -> Result<(), String> {
        for (name, n) in [("visitor", self.visitor), ("app", self.app)] {
            if n.is_some_and(|n| !(1..=RateLimit::MOST).contains(&n)) {
                return Err(format!("rate_limit: {name} must be 1 to {} requests a minute, got {}", RateLimit::MOST, n.unwrap()));
            }
        }
        Ok(())
    }
}

/// `[log]`: what the request log keeps of the app's requests.
#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct LogRules {
    /// Keep requests; false: only totals.
    pub requests: bool,
    /// Keep query strings, in paths and referrers.
    pub query: bool,
    /// Query parameters whose values are hidden, besides the common names for
    /// secrets. In any case.
    pub hide: Vec<String>,
}

impl Default for LogRules {
    fn default() -> LogRules {
        LogRules { requests: true, query: true, hide: Vec::new() }
    }
}

impl LogRules {
    /// The most names in `hide`, and the longest: each is compared on each
    /// request.
    const MAX_HIDE: (usize, usize) = (50, 100);

    fn check(&self) -> Result<(), String> {
        let (most, longest) = LogRules::MAX_HIDE;
        if self.hide.len() > most {
            return Err(format!("log: hide takes at most {most} names, got {}", self.hide.len()));
        }
        match self.hide.iter().find(|n| n.is_empty() || n.len() > longest || n.contains(['&', '=', '?', '#', ' '])) {
            Some(n) => Err(format!("log: hide {n:?}: give a query parameter's name, like \"email\"")),
            None => Ok(()),
        }
    }
}

/// What the node needs of an app's settings on every request.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RequestRules {
    pub log: LogRules,
    pub rate_limit: RateLimit,
    /// Bytes a second to visitors.
    pub bandwidth: Option<u64>,
    /// How long its answer may take to start; None: the node's.
    pub request_timeout: Option<Duration>,
    /// Machines it may run on at once; None: one.
    pub max_nodes: Option<usize>,
}

/// Only those sections of a settings file; the defaults if the file can't be
/// read (then its app doesn't start either).
pub fn request_rules(text: &str) -> RequestRules {
    toml::from_str::<AppFile>(text)
        .map(|f| RequestRules {
            bandwidth: f.bandwidth().unwrap_or_default(),
            request_timeout: f.request_timeout().unwrap_or_default(),
            max_nodes: f.max_nodes,
            log: f.log,
            rate_limit: f.rate_limit,
        })
        .unwrap_or_default()
}

/// `[[queue]]`: messages the app sends and handles later.
#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct QueueEntry {
    /// `Queue('emails')`, `Queues.on('emails', ...)`.
    pub name: String,
    pub max_batch: Option<usize>,
    pub max_wait: Option<f64>,
    pub max_retries: Option<u32>,
    pub retry_delay: Option<f64>,
    pub max_concurrency: Option<usize>,
    pub timeout: Option<f64>,
    pub dead_letter: Option<String>,
}

/// A checked [`QueueEntry`].
#[derive(Clone, Debug, PartialEq)]
pub struct QueueConfig {
    pub name: String,
    pub max_batch: usize,
    pub max_wait: Duration,
    pub max_retries: u32,
    /// None: longer after each failure.
    pub retry_delay: Option<Duration>,
    pub max_concurrency: usize,
    pub timeout: Duration,
    pub dead_letter: Option<String>,
}

/// `[[cron]]`: a job the node runs on a schedule, once for the whole fleet.
#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct CronEntry {
    /// `CronJobs.on('cleanup', ...)`.
    pub name: String,
    pub schedule: String,
    /// Whose clock the schedule is for: `Europe/Berlin`. None: UTC.
    pub timezone: Option<String>,
    pub path: Option<String>,
    pub timeout: Option<f64>,
}

/// A checked [`CronEntry`].
#[derive(Clone, Debug, PartialEq)]
pub struct CronJob {
    pub name: String,
    pub schedule: Schedule,
    /// Where the app's web server takes it; None: its `CronJobs.on` handler.
    pub path: Option<String>,
    pub timeout: Duration,
}

/// `[[postgres]]`: a Postgres database the app reaches through the node's
/// connection pool. Its real URL is the app's secret (or `[env]` value) of the
/// same name; the app gets a local URL in that variable instead.
#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PostgresBinding {
    pub binding: String,
    /// Most connections one node keeps to it for this app; None: the node's.
    pub max_connections: Option<usize>,
}

/// `[[durable_objects]]`: a namespace of durable objects. The app registers
/// the class that runs them under the same name.
#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct ObjectBinding {
    /// `DurableObjectNamespace('COUNTERS')`, `DurableObjects.register('COUNTERS', ...)`.
    pub binding: String,
}

/// `[[kv]]`: a key-value store, private to the app.
#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct KvBinding {
    /// The name the app uses for it: `Kv('CACHE')`.
    pub binding: String,
}

/// A binding name: `CACHE`, `SESSIONS_2` (upper case, digits, `_`; at
/// most 64 characters, not starting with a digit).
pub fn valid_binding(name: &str) -> bool {
    let mut chars = name.chars();
    name.len() <= 64
        && chars.next().is_some_and(|c| c.is_ascii_uppercase() || c == '_')
        && chars.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

/// An app's settings, resolved over the node's defaults.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub limits: Limits,
    pub env: BTreeMap<String, String>,
    pub listen: Listen,
    pub args: Vec<String>,
    /// Its own idle timeout; None: the node's.
    pub idle_timeout: Option<Duration>,
    /// Most copies to run when busy; None: the node's.
    pub max_copies: Option<usize>,
    /// Most requests one copy works on at once; None: the node's.
    pub max_in_flight: Option<usize>,
    /// How long its answer may take to start; None: the node's.
    pub request_timeout: Option<Duration>,
    /// Its `[[kv]]` binding names.
    pub kv: Vec<String>,
    /// Its `[[durable_objects]]` binding names.
    pub objects: Vec<String>,
    /// Its `[[postgres]]` databases.
    pub postgres: Vec<PostgresBinding>,
    /// Its `[[cron]]` jobs.
    pub cron: Vec<CronJob>,
    /// Its `[[queue]]`s.
    pub queue: Vec<QueueConfig>,
    /// Its static files' folder, relative to the settings file. `dod deploy`
    /// packs it; nodes only see the bundle.
    pub assets: Option<String>,
    /// A single-page app: a page the browser asks for that no file has gets
    /// the root `index.html`, so the app's own router shows it.
    pub spa: bool,
    /// What the request log keeps.
    pub log: LogRules,
    pub rate_limit: RateLimit,
    /// Bytes a second to visitors; None: no limit of its own.
    pub bandwidth: Option<u64>,
}

/// Settings text (empty for none) over `defaults`.
pub fn parse_settings(text: &str, defaults: &Limits) -> Result<Settings, String> {
    let file: AppFile = toml::from_str(text).map_err(|e| e.message().to_string())?;
    for key in file.env.keys() {
        if RESERVED_ENV.contains(&key.as_str()) {
            return Err(format!("env {key} is set by the runtime"));
        }
    }
    let limits = defaults.with(&file)?;
    let bandwidth = file.bandwidth()?;
    let request_timeout = file.request_timeout()?;
    let listen = file.listen.unwrap_or_default();
    // Without network, Linux gives the app its own network namespace, where
    // the runtime can't reach a TCP port.
    if listen == Listen::Port && !limits.network {
        return Err("listen = \"port\" needs network = true (the runtime connects over TCP)".into());
    }
    let idle_timeout = match file.idle_timeout {
        Some(t) if !IDLE_TIMEOUT_SECS.contains(&t) => {
            return Err(format!(
                "idle_timeout must be {} to {} seconds, got {t}",
                IDLE_TIMEOUT_SECS.start(),
                IDLE_TIMEOUT_SECS.end()
            ))
        }
        t => t.map(Duration::from_secs_f64),
    };
    if let Some(n) = file.max_copies {
        if !(1..=MAX_COPIES).contains(&n) {
            return Err(format!("max_copies must be 1 to {MAX_COPIES}, got {n}"));
        }
    }
    if let Some(n) = file.max_nodes {
        if !(1..=MAX_NODES).contains(&n) {
            return Err(format!("max_nodes must be 1 to {MAX_NODES}, got {n}"));
        }
    }
    if let Some(n) = file.max_in_flight {
        if !MAX_IN_FLIGHT.contains(&n) {
            return Err(format!("max_in_flight must be {} to {}, got {n}", MAX_IN_FLIGHT.start(), MAX_IN_FLIGHT.end()));
        }
    }
    file.log.check()?;
    file.rate_limit.check()?;
    if let Some(a) = &file.assets {
        let a = a.trim_end_matches('/');
        // Not "." either: that would publish the project's source.
        if !crate::assets::valid_path(a) {
            return Err(format!("assets {a:?}: give a folder inside the project, like \"public\""));
        }
    }
    let mut kv: Vec<String> = Vec::new();
    for b in file.kv {
        if !valid_binding(&b.binding) {
            return Err(format!(
                "kv binding {:?}: use upper case letters, digits and _, like \"CACHE\"",
                b.binding
            ));
        }
        if kv.contains(&b.binding) {
            return Err(format!("kv binding {:?} is declared twice", b.binding));
        }
        kv.push(b.binding);
    }
    let mut postgres: Vec<PostgresBinding> = Vec::new();
    for p in file.postgres {
        if !valid_binding(&p.binding) {
            return Err(format!("postgres binding {:?}: use upper case letters, digits and _, like \"DB\"", p.binding));
        }
        if postgres.iter().any(|q| q.binding == p.binding) || kv.contains(&p.binding) {
            return Err(format!("postgres binding {:?} is declared twice", p.binding));
        }
        if let Some(n) = p.max_connections {
            if !PG_MAX_CONNECTIONS.contains(&n) {
                return Err(format!(
                    "postgres {}: max_connections must be {} to {}, got {n}",
                    p.binding,
                    PG_MAX_CONNECTIONS.start(),
                    PG_MAX_CONNECTIONS.end()
                ));
            }
        }
        postgres.push(p);
    }
    let mut objects: Vec<String> = Vec::new();
    for o in file.durable_objects {
        if !valid_binding(&o.binding) {
            return Err(format!(
                "durable_objects binding {:?}: use upper case letters, digits and _, like \"COUNTERS\"",
                o.binding
            ));
        }
        if objects.contains(&o.binding) {
            return Err(format!("durable_objects binding {:?} is declared twice", o.binding));
        }
        objects.push(o.binding);
    }
    let cron = cron_jobs(file.cron)?;
    let queue = queues(file.queue)?;
    Ok(Settings { limits, env: file.env, listen, args: file.args, idle_timeout, max_copies: file.max_copies, max_in_flight: file.max_in_flight, request_timeout, kv, objects, postgres, cron, queue, assets: file.assets, spa: file.spa.unwrap_or(false), log: file.log, rate_limit: file.rate_limit, bandwidth })
}

fn cron_jobs(entries: Vec<CronEntry>) -> Result<Vec<CronJob>, String> {
    if entries.len() > MAX_CRONS {
        return Err(format!("{} cron jobs: an app may have {MAX_CRONS}", entries.len()));
    }
    let mut jobs: Vec<CronJob> = Vec::new();
    for c in entries {
        let name = c.name;
        if !crate::valid_name(&name) {
            return Err(format!("cron {name:?}: use letters, digits, - and _ in its name, like \"cleanup\""));
        }
        if jobs.iter().any(|j| j.name == name) {
            return Err(format!("cron {name:?} is declared twice"));
        }
        let schedule = Schedule::parse(&c.schedule).map_err(|e| format!("cron {name}: {e}"))?;
        let schedule = match &c.timezone {
            Some(z) => schedule.in_zone(crate::cron::zone(z).map_err(|e| format!("cron {name}: timezone {e}"))?),
            None => schedule,
        };
        if let Some(p) = &c.path {
            let ok = p.starts_with('/') && !p.starts_with("//") && p.bytes().all(|b| b.is_ascii_graphic() && b != b'#');
            if !ok {
                return Err(format!("cron {name}: path {p:?} must be a path on the app, like \"/tasks/cleanup\""));
            }
        }
        let timeout = match c.timeout {
            Some(t) if !CRON_TIMEOUT_SECS.contains(&t) => {
                return Err(format!("cron {name}: timeout must be {} to {} seconds, got {t}", CRON_TIMEOUT_SECS.start(), CRON_TIMEOUT_SECS.end()))
            }
            t => t.map_or(CRON_TIMEOUT, Duration::from_secs_f64),
        };
        jobs.push(CronJob { name, schedule, path: c.path, timeout });
    }
    Ok(jobs)
}

fn queues(entries: Vec<QueueEntry>) -> Result<Vec<QueueConfig>, String> {
    fn within<T: PartialOrd + std::fmt::Display + Copy>(queue: &str, key: &str, range: &std::ops::RangeInclusive<T>, v: Option<T>, default: T) -> Result<T, String> {
        match v {
            Some(v) if !range.contains(&v) => Err(format!("queue {queue}: {key} must be {} to {}, got {v}", range.start(), range.end())),
            v => Ok(v.unwrap_or(default)),
        }
    }
    if entries.len() > MAX_QUEUES {
        return Err(format!("{} queues: an app may have {MAX_QUEUES}", entries.len()));
    }
    let names: Vec<String> = entries.iter().map(|q| q.name.clone()).collect();
    let mut queues: Vec<QueueConfig> = Vec::new();
    for q in entries {
        let name = q.name;
        if !crate::valid_name(&name) {
            return Err(format!("queue {name:?}: use letters, digits, - and _ in its name, like \"emails\""));
        }
        if queues.iter().any(|o| o.name == name) {
            return Err(format!("queue {name:?} is declared twice"));
        }
        if let Some(d) = &q.dead_letter {
            if *d == name {
                return Err(format!("queue {name}: dead_letter must be another queue"));
            }
            if !names.contains(d) {
                return Err(format!("queue {name}: dead_letter {d:?} is no [[queue]] of this app: declare it too"));
            }
        }
        let retry_delay = match q.retry_delay {
            Some(_) => Some(Duration::from_secs_f64(within(&name, "retry_delay", &QUEUE_RETRY_DELAY_SECS, q.retry_delay, 0.0)?)),
            None => None,
        };
        queues.push(QueueConfig {
            max_batch: within(&name, "max_batch", &QUEUE_BATCH, q.max_batch, 10)?,
            max_wait: Duration::from_secs_f64(within(&name, "max_wait", &QUEUE_WAIT_SECS, q.max_wait, 0.0)?),
            max_retries: within(&name, "max_retries", &QUEUE_RETRIES, q.max_retries, QUEUE_RETRIES_DEFAULT)?,
            retry_delay,
            max_concurrency: within(&name, "max_concurrency", &QUEUE_CONCURRENCY, q.max_concurrency, 1)?,
            timeout: Duration::from_secs_f64(within(&name, "timeout", &CRON_TIMEOUT_SECS, q.timeout, CRON_TIMEOUT.as_secs_f64())?),
            dead_letter: q.dead_letter,
            name,
        });
    }
    Ok(queues)
}

/// A size in a settings file: `"256MB"`, `"1.5GB"`, `"none"`, or bytes.
#[derive(Deserialize, Debug, Clone)]
#[serde(untagged)]
pub enum Size {
    Bytes(u64),
    Text(String),
}

impl Size {
    pub fn bytes(&self) -> Result<Option<u64>, String> {
        match self {
            Size::Bytes(b) => Ok(Some(*b)),
            Size::Text(t) => parse_size(t),
        }
    }
}

/// `"512MB"` (binary units: 1MB = 1024*1024), `"1.5g"`, `"65536"`, `"none"`.
pub fn parse_size(s: &str) -> Result<Option<u64>, String> {
    let t = s.trim().to_ascii_lowercase();
    if t == "none" || t == "unlimited" {
        return Ok(None);
    }
    let split = t.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(t.len());
    let (num, unit) = t.split_at(split);
    let n: f64 = num.parse().map_err(|_| format!("bad size {s:?}"))?;
    let mult: u64 = match unit.trim() {
        "" | "b" => 1,
        "k" | "kb" | "kib" => 1 << 10,
        "m" | "mb" | "mib" => 1 << 20,
        "g" | "gb" | "gib" => 1 << 30,
        _ => return Err(format!("bad size unit in {s:?} (use KB, MB, GB)")),
    };
    Ok(Some((n * mult as f64) as u64))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_app_gets_no_more_than_the_maximum() {
        let read = |vars: &[(&str, &str)]| {
            Maximums::read(|n| vars.iter().find(|(name, _)| *name == n).map(|(_, v)| v.to_string()))
        };
        assert_eq!(read(&[("RUNTIME_MAX_MEMORY", "none"), ("RUNTIME_MAX_CPU", "")]).unwrap(), Maximums::default());
        for bad in [("RUNTIME_MAX_CPU", "0"), ("RUNTIME_MAX_PROCESSES", "-1"), ("RUNTIME_MAX_MEMORY", "lots")] {
            assert!(read(&[bad]).unwrap_err().contains(bad.0));
        }
        let max = read(&[("RUNTIME_MAX_MEMORY", "1GB"), ("RUNTIME_MAX_CPU", "2"), ("RUNTIME_MAX_PROCESSES", "100")]).unwrap();

        for ok in ["", "memory = \"1GB\"\ncpu = 2\nprocesses = 100\nopen_files = 1000000\n", "cpu = 0.5\n"] {
            assert_eq!(max.check(ok), Ok(()), "{ok}");
        }
        for (over, says) in [
            ("memory = \"none\"", "at most \"1GB\""),
            ("memory = \"1025MB\"", "at most \"1GB\""),
            ("cpu = 2.5", "cpu is more than this server allows an app: at most 2"),
            ("processes = 101", "at most 100"),
        ] {
            assert!(max.check(over).unwrap_err().contains(says), "{over}");
        }
        assert_eq!(Maximums::default().check("memory = \"none\""), Ok(()));

        // Deployed before: held to it. No limit, and the node's default, too.
        let mut limits = Limits { memory: None, cpu: None, processes: Some(512), open_files: Some(9), ..Limits::default() };
        max.hold(&mut limits);
        assert_eq!((limits.memory, limits.cpu, limits.processes, limits.open_files), (Some(1 << 30), Some(2.0), Some(100), Some(9)));
    }

    #[test]
    fn listen_and_args() {
        let s = parse_settings("", &Limits::default()).unwrap();
        assert_eq!((s.listen, s.args.len()), (Listen::Socket, 0));
        let s = parse_settings("listen = \"port\"\nargs = [\"--mode\", \"production\"]\n", &Limits::default()).unwrap();
        assert_eq!(s.listen, Listen::Port);
        assert_eq!(s.args, ["--mode", "production"]);
        assert!(parse_settings("listen = \"port\"\nnetwork = false\n", &Limits::default()).is_err());
        assert!(parse_settings("listen = \"tcp\"\n", &Limits::default()).is_err());
        assert!(parse_settings("[env]\nPORT = \"80\"\n", &Limits::default()).is_err());
    }

    #[test]
    fn assets_folder() {
        assert_eq!(parse_settings("", &Limits::default()).unwrap().assets, None);
        let s = parse_settings("assets = \"public\"\n", &Limits::default()).unwrap();
        assert_eq!(s.assets.as_deref(), Some("public"));
        assert!(parse_settings("assets = \"web/dist/\"\n", &Limits::default()).is_ok());
        for bad in ["../site", "/var/www", "", "a/../b", ".", "./"] {
            assert!(parse_settings(&format!("assets = {bad:?}\n"), &Limits::default()).is_err(), "{bad}");
        }
    }

    #[test]
    fn idle_timeout() {
        assert_eq!(parse_settings("", &Limits::default()).unwrap().idle_timeout, None);
        let s = parse_settings("idle_timeout = 120\n", &Limits::default()).unwrap();
        assert_eq!(s.idle_timeout, Some(Duration::from_secs(120)));
        let s = parse_settings("idle_timeout = 7.5\n", &Limits::default()).unwrap();
        assert_eq!(s.idle_timeout, Some(Duration::from_millis(7500)));
        assert!(parse_settings("idle_timeout = 1\n", &Limits::default()).is_err());
        assert!(parse_settings("idle_timeout = 3600\n", &Limits::default()).is_err());
        assert!(parse_settings("idle_timeout = \"2m\"\n", &Limits::default()).is_err());
    }

    #[test]
    fn max_copies() {
        assert_eq!(parse_settings("", &Limits::default()).unwrap().max_copies, None);
        assert_eq!(parse_settings("max_copies = 4\n", &Limits::default()).unwrap().max_copies, Some(4));
        assert_eq!(parse_settings("max_copies = 1\n", &Limits::default()).unwrap().max_copies, Some(1));
        assert!(parse_settings("max_copies = 0\n", &Limits::default()).is_err());
        assert!(parse_settings("max_copies = 17\n", &Limits::default()).is_err());
        assert_eq!(request_rules("max_nodes = 3\n").max_nodes, Some(3));
        assert_eq!(request_rules("").max_nodes, None);
        assert!(parse_settings("max_nodes = 3\n", &Limits::default()).is_ok());
        assert!(parse_settings("max_nodes = 0\n", &Limits::default()).is_err());
        assert!(parse_settings("max_nodes = 65\n", &Limits::default()).is_err());
        assert_eq!(parse_settings("max_in_flight = 500\n", &Limits::default()).unwrap().max_in_flight, Some(500));
        assert!(parse_settings("max_in_flight = 0\n", &Limits::default()).is_err());
    }

    #[test]
    fn request_timeout() {
        assert_eq!(parse_settings("", &Limits::default()).unwrap().request_timeout, None);
        let s = parse_settings("request_timeout = 120\n", &Limits::default()).unwrap();
        assert_eq!(s.request_timeout, Some(Duration::from_secs(120)));
        assert_eq!(request_rules("request_timeout = 1.5\n").request_timeout, Some(Duration::from_millis(1500)));
        for bad in ["0", "0.5", "3601", "\"2m\""] {
            assert!(parse_settings(&format!("request_timeout = {bad}\n"), &Limits::default()).is_err(), "{bad}");
        }
    }

    #[test]
    fn request_log_rules() {
        let parse = |t: &str| parse_settings(t, &Limits::default()).map(|s| s.log);
        assert_eq!(parse("").unwrap(), LogRules { requests: true, query: true, hide: vec![] });
        let l = parse("[log]\nquery = false\nhide = [\"email\", \"user[phone]\"]\n").unwrap();
        assert_eq!(l, LogRules { requests: true, query: false, hide: vec!["email".into(), "user[phone]".into()] });
        assert!(!parse("[log]\nrequests = false\n").unwrap().requests);
        for bad in ["hide = [\"\"]", "hide = [\"a=b\"]", "hide = \"email\"", "path = false"] {
            assert!(parse(&format!("[log]\n{bad}\n")).is_err(), "{bad}");
        }
        assert_eq!(request_rules("[log]\nquery = false\n").log, LogRules { query: false, ..Default::default() });
        assert_eq!(request_rules("not = [toml"), RequestRules::default());
    }

    #[test]
    fn disk_and_bandwidth() {
        let max = Maximums { disk: Some(100 << 20), bandwidth: Some(1 << 20), ..Default::default() };
        let s = parse_settings("disk = \"50MB\"\nbandwidth = \"64KB\"\n", &Limits::default()).unwrap();
        assert_eq!((s.limits.disk, s.bandwidth), (Some(50 << 20), Some(64 << 10)));
        assert_eq!(request_rules("bandwidth = \"64KB\"\n").bandwidth, Some(64 << 10));
        assert!(parse_settings("bandwidth = \"1KB\"\n", &Limits::default()).is_err());
        for ok in ["", "disk = \"100MB\"", "bandwidth = \"1MB\"", "bandwidth = \"none\""] {
            assert_eq!(max.check(ok), Ok(()), "{ok}");
        }
        let e = max.check("disk = \"none\"").unwrap_err();
        assert!(e.contains("disk") && e.contains("100MB"), "{e}");
        let e = max.check("bandwidth = \"2MB\"").unwrap_err();
        assert!(e.contains("bandwidth") && e.contains("1MB"), "{e}");
    }

    #[test]
    fn rate_limits() {
        let parse = |t: &str| parse_settings(t, &Limits::default()).map(|s| s.rate_limit);
        assert_eq!(parse("").unwrap(), RateLimit::default());
        assert_eq!(parse("[rate_limit]\nvisitor = 300\n").unwrap(), RateLimit { visitor: Some(300), app: None });
        assert_eq!(request_rules("[rate_limit]\napp = 9\n").rate_limit.app, Some(9));
        for bad in ["visitor = 0", "app = 10000001", "visitor = -1", "ip = 3"] {
            assert!(parse(&format!("[rate_limit]\n{bad}\n")).is_err(), "{bad}");
        }
    }

    #[test]
    fn cron_jobs() {
        let parse = |t: &str| parse_settings(t, &Limits::default()).map(|s| s.cron);
        let jobs = parse("[[cron]]\nname = \"cleanup\"\nschedule = \"0 8 * * *\"\n[[cron]]\nname = \"sync\"\nschedule = \"*/5 * * * *\"\npath = \"/tasks/sync?full=1\"\ntimeout = 60\n").unwrap();
        assert_eq!((jobs[0].name.as_str(), jobs[0].timeout, &jobs[0].path), ("cleanup", CRON_TIMEOUT, &None));
        assert_eq!((jobs[1].timeout.as_secs(), jobs[1].path.as_deref()), (60, Some("/tasks/sync?full=1")));
        let job = |extra: &str| parse(&format!("[[cron]]\nname = \"a\"\nschedule = \"0 8 * * *\"\n{extra}"));
        assert!(job("").is_ok());
        assert_ne!(job("timezone = \"Europe/Berlin\"\n").unwrap()[0].schedule, job("").unwrap()[0].schedule);
        assert!(job("timezone = \"Mars\"\n").unwrap_err().contains("cron a: timezone \"Mars\" is no time zone"));
        for bad in ["path = \"tasks\"\n", "path = \"//evil.com/x\"\n", "path = \"/a b\"\n", "timeout = 0\n", "timeout = 90000\n", "every = 5\n"] {
            assert!(job(bad).is_err(), "{bad}");
        }
        assert!(job("[[cron]]\nname = \"a\"\nschedule = \"0 9 * * *\"\n").unwrap_err().contains("twice"));
        assert!(parse("[[cron]]\nname = \"a b\"\nschedule = \"0 8 * * *\"\n").is_err());
        let e = parse("[[cron]]\nname = \"a\"\nschedule = \"0 25 * * *\"\n").unwrap_err();
        assert!(e.contains("cron a") && e.contains("hour"), "{e}");
    }

    #[test]
    fn queues() {
        let parse = |t: &str| parse_settings(t, &Limits::default()).map(|s| s.queue);
        let q = parse("[[queue]]\nname = \"emails\"\ndead_letter = \"failed\"\nmax_wait = 2.5\nretry_delay = 30\n[[queue]]\nname = \"failed\"\n").unwrap();
        assert_eq!((q[0].dead_letter.as_deref(), q[0].max_wait, q[0].retry_delay), (Some("failed"), Duration::from_millis(2500), Some(Duration::from_secs(30))));
        assert_eq!((q[1].max_batch, q[1].max_retries, q[1].max_concurrency, q[1].retry_delay, q[1].timeout), (10, 3, 1, None, CRON_TIMEOUT));
        let queue = |extra: &str| parse(&format!("[[queue]]\nname = \"a\"\n{extra}"));
        assert!(queue("max_retries = 0\n").is_ok());
        for bad in ["max_batch = 0\n", "max_batch = 101\n", "max_wait = 61\n", "max_wait = -1\n", "max_retries = 101\n", "max_concurrency = 0\n", "timeout = 0\n", "size = 1\n", "[[queue]]\nname = \"a\"\n", "dead_letter = \"a\"\n"] {
            assert!(queue(bad).is_err(), "{bad}");
        }
        assert!(queue("dead_letter = \"b\"\n").unwrap_err().contains("declare it"));
        assert!(parse("[[queue]]\nname = \"a b\"\n").is_err());
    }

    #[test]
    fn postgres_bindings() {
        let s = parse_settings("[[postgres]]\nbinding = \"DB\"\n[[postgres]]\nbinding = \"ANALYTICS\"\nmax_connections = 4\n", &Limits::default()).unwrap();
        assert_eq!(s.postgres.len(), 2);
        assert_eq!(s.postgres[1].max_connections, Some(4));
        assert!(parse_settings("[[postgres]]\nbinding = \"db\"\n", &Limits::default()).is_err());
        assert!(parse_settings("[[postgres]]\nbinding = \"DB\"\n[[postgres]]\nbinding = \"DB\"\n", &Limits::default()).is_err());
        assert!(parse_settings("[[postgres]]\nbinding = \"DB\"\nmax_connections = 0\n", &Limits::default()).is_err());
        assert!(parse_settings("[[postgres]]\nbinding = \"DB\"\nurl = \"x\"\n", &Limits::default()).is_err());
    }

    #[test]
    fn kv_bindings() {
        let s = parse_settings("[[kv]]\nbinding = \"CACHE\"\n[[kv]]\nbinding = \"SESSIONS_2\"\n", &Limits::default()).unwrap();
        assert_eq!(s.kv, ["CACHE", "SESSIONS_2"]);
        assert!(parse_settings("", &Limits::default()).unwrap().kv.is_empty());
        assert!(parse_settings("[[kv]]\nbinding = \"cache\"\n", &Limits::default()).is_err());
        assert!(parse_settings("[[kv]]\nbinding = \"2X\"\n", &Limits::default()).is_err());
        assert!(parse_settings("[[kv]]\nbinding = \"A\"\n[[kv]]\nbinding = \"A\"\n", &Limits::default()).is_err());
        assert!(parse_settings("[[kv]]\nname = \"A\"\n", &Limits::default()).is_err());
    }

    #[test]
    fn durable_object_bindings() {
        let text = "[[durable_objects]]\nbinding = \"COUNTERS\"\n";
        assert_eq!(parse_settings(text, &Limits::default()).unwrap().objects, ["COUNTERS"]);
        let bad = |t: &str| parse_settings(t, &Limits::default()).is_err();
        assert!(bad("[[durable_objects]]\nbinding = \"counters\"\n"));
        assert!(bad("[[durable_objects]]\nbinding = \"C\"\nclass = \"Counter\"\n"));
        assert!(bad(&format!("{text}{text}")));
    }

    #[test]
    fn sizes() {
        assert_eq!(parse_size("512MB"), Ok(Some(512 << 20)));
        assert_eq!(parse_size("1.5g"), Ok(Some(3 << 29)));
        assert_eq!(parse_size("65536"), Ok(Some(65536)));
        assert_eq!(parse_size("none"), Ok(None));
        assert!(parse_size("12 parsecs").is_err());
        assert!(parse_size("MB").is_err());
    }
}
