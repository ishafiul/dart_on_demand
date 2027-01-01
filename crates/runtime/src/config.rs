//! Settings, read once from `RUNTIME_*` environment variables.

use std::net::SocketAddr;
use std::path::PathBuf;

use crate::catalog::limits::{parse_size, Limits};
use store::url::AppUrls;
use std::time::Duration;

pub struct Config {
    /// Explicit RUNTIME_LISTEN address, or None for loopback on `port` (v4 + v6).
    pub listen: Option<String>,
    pub port: u16,
    /// RUNTIME_PUBLIC_URL: where apps are reached, `https://{app}.dod.run`.
    /// Each app gets its own address in `APP_URL` (and its parts).
    pub public_url: AppUrls,
    /// RUNTIME_X_APP: `on` lets a request name its app with an `x-app`
    /// header, lists the apps on error pages and says why one failed; `off`
    /// doesn't. None: on while apps are reached at `*.localhost`.
    pub x_app: Option<bool>,
    pub apps_dir: PathBuf,
    /// RUNTIME_BUCKET: serve apps deployed with `dod deploy` instead of
    /// the files in `apps_dir`. A path or `file://` URL.
    pub bucket: Option<String>,
    /// Local copies of builds from the bucket.
    pub cache_dir: PathBuf,
    /// RUNTIME_DATA: what apps store (kv).
    pub data_dir: PathBuf,
    /// RUNTIME_METRICS_LISTEN: where `/metrics` is, for Prometheus. None: off.
    pub metrics_listen: Option<SocketAddr>,
    /// RUNTIME_METRICS_TOKEN: what a scrape must send.
    pub metrics_token: Option<String>,
    /// RUNTIME_PEER_PORT: where this node takes the other nodes' connections,
    /// while there are others.
    pub peer_port: u16,
    /// RUNTIME_PEER_ADDRESS: how they reach it, if not at the address its
    /// reports come from.
    pub peer_address: Option<String>,
    /// Set by hand instead, for a private network: where other nodes send
    /// requests for what this node owns, over plain HTTP.
    pub peer_listen: Option<String>,
    /// How other nodes reach `peer_listen`: `http://10.0.0.2:8091`.
    pub peer_url: Option<String>,
    /// Shared by all nodes.
    pub peer_token: Option<String>,
    pub kv_durability: crate::platform::kv::Durability,
    /// Where kv data goes, if not `bucket`.
    pub kv_bucket: Option<String>,
    /// An unused kv cell is let go after this long.
    pub kv_release: Duration,
    /// Most kv writes per app per calendar month; None: no limit.
    pub kv_write_limit: Option<u64>,
    /// Most bytes one store may hold, and an app in all of its stores.
    pub kv_store_limit: Option<u64>,
    pub kv_app_limit: Option<u64>,
    /// Most queue messages an app may send per calendar month; None: no limit.
    pub queue_limit: Option<u64>,
    /// How often the bucket is checked for deploys.
    pub deploy_poll: Duration,
    /// RUNTIME_API: the deploy service, for apps with secrets.
    pub api: Option<String>,
    /// RUNTIME_NODE_TOKEN: this node's token there (`api node add`).
    pub node_token: Option<String>,
    /// RUNTIME_UPDATE_FILE: where this node writes the release the console
    /// asks it to update to; a root-owned systemd unit from the installer
    /// watches it and runs the installer. None: it can't update itself.
    pub update_file: Option<PathBuf>,
    /// Where app processes put their Unix sockets: a private folder (0700).
    /// Under systemd, inside its RuntimeDirectory (`/run/dod-node`).
    pub socket_dir: PathBuf,
    /// RUNTIME_APPS_FIREWALL: a file the firewall script writes this node's
    /// pid to once it blocked what apps may not reach. Apps don't start until
    /// it has.
    pub apps_firewall: Option<PathBuf>,
    /// `dartaotruntime`, which runs `.aot` snapshots.
    pub aot_runtime: PathBuf,
    /// How long an app runs without requests before it stops, unless its
    /// settings say otherwise.
    pub idle_timeout: Duration,
    /// RUNTIME_APPS_MEMORY: how much memory all app processes together may
    /// use. Over it, idle apps stop before their timeout, the least recently
    /// used first. None: no budget.
    pub apps_memory: Option<u64>,
    /// RUNTIME_MAX_COPIES: how many copies of one busy app may run, unless its
    /// settings say otherwise. Default: half the cores (at least 1).
    pub max_copies: usize,
    /// RUNTIME_EXTRA_COPIES: how many copies beyond the first all apps
    /// together may run, so busy apps leave CPU for the node and each other.
    /// Default: the cores minus 2.
    pub extra_copies: usize,
    /// RUNTIME_MAX_IN_FLIGHT: requests one copy of an app works on at once
    /// before the node answers 503, unless its settings say otherwise.
    pub max_in_flight: usize,
    /// RUNTIME_PG_*: the Postgres pool.
    pub pg: crate::pg::PgConfig,
    pub startup_timeout: Duration,
    pub request_timeout: Duration,
    pub stop_grace: Duration,
    pub stats_interval: Duration,
    pub req_log: ReqLogLevel,
    /// RUNTIME_TRUSTED_PROXIES: whose `X-Forwarded-For` names the client,
    /// besides proxies on this machine.
    pub trusted_proxies: crate::proxy::client::TrustedProxies,
    /// Spare kept-alive connections per app process.
    pub pool_max_idle: usize,
    pub sandbox: SandboxMode,
    /// RUNTIME_SECCOMP: on Linux, a seccomp filter in the sandbox (no
    /// running programs unless `subprocess`, no risky kernel interfaces).
    pub seccomp: bool,
    /// cgroup v2 directory the node may manage (Linux); default: its own.
    pub cgroup_root: Option<PathBuf>,
    /// The apps with addresses of their own in RUNTIME_APPS_PRIVATE_ALLOW
    /// (`app=address`): each gets a cgroup the firewall knows by its name.
    pub net_apps: Vec<String>,
    /// Limits for apps whose `<name>.toml` doesn't set them.
    pub default_limits: Limits,
    /// `RUNTIME_MAX_*`: the most any app gets, whatever its settings say.
    pub maximums: store::settings::Maximums,
}

/// Others can reach an address that isn't this machine's own, and apps' names
/// and traffic are nobody else's business.
fn check_metrics(listen: Option<SocketAddr>, token: Option<&str>) -> Result<(), String> {
    use store::metrics::MIN_TOKEN;
    match (listen, token) {
        (_, Some(t)) if t.len() < MIN_TOKEN => {
            Err(format!("RUNTIME_METRICS_TOKEN is too short: make one of at least {MIN_TOKEN} characters with `openssl rand -hex 32`"))
        }
        (Some(l), None) if !l.ip().is_loopback() => {
            Err(format!("RUNTIME_METRICS_LISTEN={l} can be reached from outside: set RUNTIME_METRICS_TOKEN too"))
        }
        _ => Ok(()),
    }
}

/// The apps named in `10.0.0.5,shop=10.0.0.6:5432`, once each. The firewall
/// script reads the addresses, and refuses a list it can't read.
fn net_apps(list: &str) -> Vec<String> {
    let mut apps: Vec<String> = Vec::new();
    for app in list.split([',', ' ']).filter_map(|e| Some(e.split_once('=')?.0)) {
        if store::valid_name(app) && !apps.iter().any(|a| a == app) {
            apps.push(app.to_string());
        }
    }
    apps
}

impl Config {
    /// What the platform (kv, durable objects) needs of these.
    pub fn platform(&self) -> crate::platform::PlatformConfig {
        // Other nodes need a bucket they all reach, and a deploy service to
        // hear of each other.
        let shared = |b: &Option<String>| b.as_ref().is_some_and(|b| b.starts_with("s3://"));
        let fleet = shared(&self.bucket) && self.api.is_some() && self.node_token.is_some();
        crate::platform::PlatformConfig {
            link: fleet.then(|| crate::platform::link::LinkConfig { port: self.peer_port, address: self.peer_address.clone() }),
            data_dir: self.data_dir.clone(),
            bucket: self.bucket.clone(),
            kv_bucket: self.kv_bucket.clone(),
            peer_listen: self.peer_listen.clone(),
            peer_url: self.peer_url.clone(),
            peer_token: self.peer_token.clone(),
            kv_durability: self.kv_durability,
            kv_release: self.kv_release,
            kv_write_limit: self.kv_write_limit,
            kv_store_limit: self.kv_store_limit,
            kv_app_limit: self.kv_app_limit,
            queue_limit: self.queue_limit,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SandboxMode {
    /// The best sandbox this machine offers; none if there is none (logged).
    Auto,
    /// Refuse to start without a sandbox.
    Required,
    /// No sandbox (clean environment, private dir and limits still apply).
    None,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ReqLogLevel {
    /// Every request, with CPU and memory for requests that ran alone.
    All,
    /// Only responses with status >= 400.
    Errors,
    Off,
}

impl ReqLogLevel {
    pub fn describe(self) -> &'static str {
        match self {
            ReqLogLevel::All => "all",
            ReqLogLevel::Errors => "errors only",
            ReqLogLevel::Off => "off",
        }
    }
}

/// Seconds, like `20` or `0.5`. An empty variable is as good as none.
fn env_secs(name: &str, default: f64) -> Result<Duration, String> {
    secs(name, &std::env::var(name).unwrap_or_default(), default)
}

fn secs(name: &str, v: &str, default: f64) -> Result<Duration, String> {
    let n = match v.trim() {
        "" => default,
        v => v.parse().map_err(|_| format!("{name}={v:?} is not a number of seconds, like 20"))?,
    };
    Duration::try_from_secs_f64(n).map_err(|_| format!("{name}={v:?} is not a number of seconds from 0"))
}

fn env_parse<T: std::str::FromStr>(name: &str, default: T) -> Result<T, String> {
    match std::env::var(name).unwrap_or_default().trim() {
        "" => Ok(default),
        v => v.parse().map_err(|_| format!("{name}={v:?} is not a valid number")),
    }
}

fn env_bool(name: &str, default: bool) -> Result<bool, String> {
    match std::env::var(name).as_deref() {
        Err(_) => Ok(default),
        Ok("1" | "true" | "yes" | "on") => Ok(true),
        Ok("0" | "false" | "no" | "off") => Ok(false),
        Ok(v) => Err(format!("{name}={v:?} is not true|false")),
    }
}

fn env_opt<T: std::str::FromStr>(name: &str, default: Option<T>) -> Result<Option<T>, String> {
    match std::env::var(name).as_deref() {
        Err(_) => Ok(default),
        Ok("none" | "unlimited") => Ok(None),
        Ok(v) => v.parse().map(Some).map_err(|_| format!("{name}={v:?} is not a number")),
    }
}

/// `"6GB"`, `"75%"` (of this machine's memory) or `"none"`; default 75%.
fn apps_memory() -> Result<Option<u64>, String> {
    let v = std::env::var("RUNTIME_APPS_MEMORY").unwrap_or_else(|_| "75%".into());
    let total = || {
        let mut sys = sysinfo::System::new();
        sys.refresh_memory();
        Some(sys.total_memory()).filter(|&t| t > 0)
    };
    match v.trim().strip_suffix('%') {
        Some(p) => {
            let p: f64 = p.trim().parse().ok().filter(|p| *p > 0.0 && *p <= 100.0)
                .ok_or(format!("RUNTIME_APPS_MEMORY={v:?} is not a percentage from 1 to 100"))?;
            Ok(total().map(|t| (t as f64 * p / 100.0) as u64))
        }
        None => parse_size(&v).map_err(|e| format!("RUNTIME_APPS_MEMORY: {e}")),
    }
}

fn find_aot_runtime() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("RUNTIME_AOT_BIN") {
        return Some(PathBuf::from(p));
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|d| d.join("dartaotruntime")).find(|p| p.is_file())
}

impl Config {
    pub fn from_env() -> Result<Config, String> {
        let aot_runtime = find_aot_runtime().ok_or(
            "cannot find `dartaotruntime`. Set RUNTIME_AOT_BIN=/path/to/dart-sdk/bin/dartaotruntime",
        )?;
        let req_log = match std::env::var("RUNTIME_REQ_LOG").as_deref() {
            Ok("errors") => ReqLogLevel::Errors,
            Ok("off") => ReqLogLevel::Off,
            Ok("all") | Err(_) => ReqLogLevel::All,
            Ok(v) => return Err(format!("RUNTIME_REQ_LOG={v:?} is not all|errors|off")),
        };
        let sandbox = match std::env::var("RUNTIME_SANDBOX").as_deref() {
            Ok("auto") | Err(_) => SandboxMode::Auto,
            Ok("required") => SandboxMode::Required,
            Ok("none") => SandboxMode::None,
            Ok(v) => return Err(format!("RUNTIME_SANDBOX={v:?} is not auto|required|none")),
        };
        let memory = match std::env::var("RUNTIME_MEMORY") {
            Ok(v) => parse_size(&v).map_err(|e| format!("RUNTIME_MEMORY: {e}"))?,
            Err(_) => Some(512 << 20),
        };
        let disk = match std::env::var("RUNTIME_DISK") {
            Ok(v) => parse_size(&v).map_err(|e| format!("RUNTIME_DISK: {e}"))?,
            Err(_) => Some(1 << 30),
        };
        let default_limits = Limits {
            disk,
            memory,
            cpu: env_opt("RUNTIME_CPU", None)?,
            open_files: env_opt("RUNTIME_OPEN_FILES", Some(4096))?,
            processes: env_opt("RUNTIME_PROCESSES", Some(512))?,
            network: env_bool("RUNTIME_NETWORK", true)?,
            subprocess: env_bool("RUNTIME_SUBPROCESS", false)?,
        };
        let kv_durability = match std::env::var("RUNTIME_KV_DURABILITY").as_deref() {
            Ok("bucket") | Err(_) => crate::platform::kv::Durability::Bucket,
            Ok("local") => crate::platform::kv::Durability::Local,
            Ok(v) => return Err(format!("RUNTIME_KV_DURABILITY={v:?} is not bucket|local")),
        };
        let nonempty = |n: &str| std::env::var(n).ok().filter(|v| !v.is_empty());
        let megabytes = |n: &str, default: u64| match nonempty(n).as_deref() {
            None => Ok(Some(default << 20)),
            Some("none") => Ok(None),
            Some(v) => match v.parse::<u64>().ok().filter(|n| (1..1 << 30).contains(n)) {
                Some(mb) => Ok(Some(mb << 20)),
                None => Err(format!("{n}={v:?} is not a number over 0, or none")),
            },
        };
        let peer_listen = nonempty("RUNTIME_PEER_LISTEN");
        let peer_url = match (&peer_listen, nonempty("RUNTIME_PEER_URL")) {
            (_, Some(u)) => Some(u.trim_end_matches('/').to_string()),
            (Some(l), None) if !l.starts_with("0.0.0.0") && !l.starts_with("[::]") => Some(format!("http://{l}")),
            (Some(l), None) => return Err(format!("RUNTIME_PEER_LISTEN={l} listens on every address: set RUNTIME_PEER_URL to the one other nodes use")),
            (None, None) => None,
        };
        let peer_token = nonempty("RUNTIME_PEER_TOKEN");
        if peer_listen.is_some() && peer_token.is_none() {
            return Err("RUNTIME_PEER_LISTEN needs RUNTIME_PEER_TOKEN (the same on every node)".into());
        }
        let port = env_parse("RUNTIME_PORT", 8080)?;
        let public_url = match std::env::var("RUNTIME_PUBLIC_URL").ok().filter(|v| !v.is_empty()) {
            Some(v) => AppUrls::parse(&v).map_err(|e| format!("RUNTIME_PUBLIC_URL={e}"))?,
            None => AppUrls::parse(&format!("http://{{app}}.localhost:{port}"))?,
        };
        let metrics_listen: Option<SocketAddr> = nonempty("RUNTIME_METRICS_LISTEN")
            .map(|v| v.parse().map_err(|_| format!("RUNTIME_METRICS_LISTEN={v:?}: want an address and a port, like 127.0.0.1:9464")))
            .transpose()?;
        let metrics_token = nonempty("RUNTIME_METRICS_TOKEN");
        check_metrics(metrics_listen, metrics_token.as_deref())?;
        let x_app = match nonempty("RUNTIME_X_APP").as_deref() {
            None => None,
            Some("on") => Some(true),
            Some("off") => Some(false),
            Some(v) => return Err(format!("RUNTIME_X_APP={v:?} is not on|off")),
        };
        Ok(Config {
            x_app,
            listen: std::env::var("RUNTIME_LISTEN").ok(),
            port,
            public_url,
            apps_dir: std::env::var("RUNTIME_APPS").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("./apps")),
            bucket: std::env::var("RUNTIME_BUCKET").ok().filter(|b| !b.is_empty()),
            cache_dir: std::env::var("RUNTIME_CACHE").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("./.cache/builds")),
            data_dir: std::env::var("RUNTIME_DATA").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("./.data/node")),
            metrics_listen,
            metrics_token,
            peer_port: env_parse("RUNTIME_PEER_PORT", 8091)?,
            peer_address: nonempty("RUNTIME_PEER_ADDRESS"),
            peer_listen,
            peer_url,
            peer_token,
            kv_durability,
            kv_bucket: nonempty("RUNTIME_KV_BUCKET"),
            kv_release: env_secs("RUNTIME_KV_RELEASE", 300.0)?,
            kv_write_limit: match nonempty("RUNTIME_KV_WRITE_LIMIT").as_deref() {
                None => Some(30_000),
                Some("none") => None,
                Some(v) => Some(v.parse().map_err(|_| format!("RUNTIME_KV_WRITE_LIMIT={v:?} is not a number or none"))?),
            },
            kv_store_limit: megabytes("RUNTIME_KV_STORE_MAX_MB", 256)?,
            kv_app_limit: megabytes("RUNTIME_KV_APP_MAX_MB", 1024)?,
            queue_limit: match nonempty("RUNTIME_QUEUE_LIMIT").as_deref() {
                None => Some(30_000),
                Some("none") => None,
                Some(v) => match v.parse() {
                    Ok(n) if n > 0 => Some(n),
                    _ => return Err(format!("RUNTIME_QUEUE_LIMIT={v:?} is not a number over 0, or none")),
                },
            },
            deploy_poll: env_secs("RUNTIME_DEPLOY_POLL", 1.0)?,
            api: std::env::var("RUNTIME_API").ok().filter(|v| !v.is_empty()),
            node_token: std::env::var("RUNTIME_NODE_TOKEN").ok().filter(|v| !v.is_empty()),
            update_file: std::env::var("RUNTIME_UPDATE_FILE").ok().filter(|v| !v.is_empty()).map(PathBuf::from),
            // Short path: Unix socket paths are limited to ~104 bytes on macOS.
            socket_dir: match std::env::var("RUNTIME_DIRECTORY").ok().and_then(|d| d.split(':').next().map(str::to_string)) {
                Some(d) if !d.is_empty() => PathBuf::from(d).join("apps"),
                _ => PathBuf::from(format!("/tmp/runtime-{}", std::process::id())),
            },
            apps_firewall: nonempty("RUNTIME_APPS_FIREWALL").map(PathBuf::from),
            aot_runtime,
            idle_timeout: env_secs("RUNTIME_IDLE_TIMEOUT", 20.0)?,
            apps_memory: apps_memory()?,
            max_copies: match nonempty("RUNTIME_MAX_COPIES") {
                None => (std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1) / 2).clamp(1, store::settings::MAX_COPIES),
                Some(v) => match v.parse::<usize>() {
                    Ok(n) if (1..=store::settings::MAX_COPIES).contains(&n) => n,
                    _ => return Err(format!("RUNTIME_MAX_COPIES={v:?}: use 1 to {}", store::settings::MAX_COPIES)),
                },
            },
            extra_copies: match nonempty("RUNTIME_EXTRA_COPIES") {
                None => std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1).saturating_sub(2),
                Some(v) => v.parse().map_err(|_| format!("RUNTIME_EXTRA_COPIES={v:?} is not a number"))?,
            },
            max_in_flight: match nonempty("RUNTIME_MAX_IN_FLIGHT") {
                None => 1000,
                Some(v) => match v.parse::<usize>() {
                    Ok(n) if store::settings::MAX_IN_FLIGHT.contains(&n) => n,
                    _ => return Err(format!("RUNTIME_MAX_IN_FLIGHT={v:?}: use 1 to {}", store::settings::MAX_IN_FLIGHT.end())),
                },
            },
            pg: crate::pg::PgConfig {
                listen: match nonempty("RUNTIME_PG_LISTEN").as_deref() {
                    None => Some("127.0.0.1:0".into()),
                    Some("off") => None,
                    Some(v) => Some(v.to_string()),
                },
                allow_private: env_bool("RUNTIME_PG_ALLOW_PRIVATE", false)?,
                max_connections: match nonempty("RUNTIME_PG_MAX_CONNECTIONS") {
                    None => 10,
                    Some(v) => match v.parse::<usize>() {
                        Ok(n) if store::settings::PG_MAX_CONNECTIONS.contains(&n) => n,
                        _ => return Err(format!("RUNTIME_PG_MAX_CONNECTIONS={v:?}: use 1 to {}", store::settings::PG_MAX_CONNECTIONS.end())),
                    },
                },
                idle: env_secs("RUNTIME_PG_IDLE", 300.0)?,
                wait: env_secs("RUNTIME_PG_WAIT", 10.0)?,
                ca_dir: nonempty("RUNTIME_PG_CA_DIR").unwrap_or_else(|| "/etc/dod/ca".into()).into(),
            },
            startup_timeout: env_secs("RUNTIME_STARTUP_TIMEOUT", 10.0)?,
            request_timeout: env_secs("RUNTIME_REQUEST_TIMEOUT", 30.0)?,
            stop_grace: env_secs("RUNTIME_STOP_GRACE", 5.0)?,
            stats_interval: env_secs("RUNTIME_STATS_INTERVAL", 5.0)?,
            req_log,
            trusted_proxies: std::env::var("RUNTIME_TRUSTED_PROXIES")
                .unwrap_or_default()
                .parse()
                .map_err(|e| format!("RUNTIME_TRUSTED_PROXIES: {e}"))?,
            pool_max_idle: env_parse("RUNTIME_POOL_MAX_IDLE", 256)?,
            sandbox,
            seccomp: env_bool("RUNTIME_SECCOMP", true)?,
            net_apps: net_apps(&std::env::var("RUNTIME_APPS_PRIVATE_ALLOW").unwrap_or_default()),
            cgroup_root: std::env::var_os("RUNTIME_CGROUP").map(PathBuf::from),
            default_limits,
            maximums: store::settings::Maximums::from_env()?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mistyped_seconds_are_refused() {
        let read = |v: &str| secs("RUNTIME_IDLE_TIMEOUT", v, 20.0);
        assert_eq!(read("").unwrap(), Duration::from_secs(20));
        assert_eq!(read(" 0.5 ").unwrap(), Duration::from_millis(500));
        for bad in ["20s", "-1", "inf", "NaN", "1e300"] {
            assert!(read(bad).unwrap_err().contains("RUNTIME_IDLE_TIMEOUT"), "{bad}");
        }
    }

    #[test]
    fn metrics_outside_need_a_token() {
        let at = |a: &str| Some(a.parse().unwrap());
        let long = Some("0123456789abcdef");
        for (listen, token, ok) in [
            (None, None, true),
            (at("127.0.0.1:9464"), None, true),
            (at("[::1]:9464"), None, true),
            (at("0.0.0.0:9464"), None, false),
            (at("10.0.0.2:9464"), None, false),
            (at("10.0.0.2:9464"), long, true),
            (at("127.0.0.1:9464"), Some("short"), false),
        ] {
            assert_eq!(check_metrics(listen, token).is_ok(), ok, "{listen:?} {token:?}");
        }
    }

    #[test]
    fn apps_with_addresses_of_their_own() {
        assert_eq!(net_apps("10.0.0.5, shop=10.0.0.6:5432,shop=fd00::1,blog=10.0.0.7,../x=1"), ["shop", "blog"]);
        assert!(net_apps("").is_empty());
    }
}
