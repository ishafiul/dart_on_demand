//! One node: the registry, the supervisor, and the proxy, run together until
//! SIGINT/SIGTERM.
//!
//! On several machines, each runs a node like this one. The main one may
//! share visitors' requests with the others: see [`crate::router`].

pub mod cron;
pub mod metrics;
pub mod objects;
pub mod peers;
pub mod report;
pub mod stats;
pub mod work;

use std::sync::Arc;

use crate::apps::{Registry, Supervisor};
use crate::catalog::secrets::{SecretsClient, Service};
use crate::catalog::{BucketCatalog, Catalog, DirCatalog};
use crate::config::Config;
use crate::launcher::{DartAot, Launcher};
use crate::platform::link::write_private;
use crate::platform::Platform;
use crate::proxy;
use crate::telemetry::log::{self, cont, log, Event};

/// How long a stopping node tries to send its last report. The service
/// manager kills it 30 seconds after asking it to stop.
const LAST_REPORT: std::time::Duration = std::time::Duration::from_secs(5);

pub struct Node {
    pub cfg: Config,
    pub apps: Registry,
    pub supervisor: Supervisor,
    /// Where apps are reached, for their `APP_URL`; the deploy service
    /// changes it when an admin sets the apps' domain.
    pub app_urls: Arc<std::sync::RwLock<store::url::AppUrls>>,
    /// The deploy service (RUNTIME_API), if it has one.
    pub service: Option<Service>,
    /// The key for secrets sealed in the bucket.
    pub env_keys: Option<Arc<EnvKeys>>,
    /// Shares visitors' requests with the other nodes, on the main one.
    pub router: crate::router::Router,
    /// The builds it runs: its platform and Dart version.
    pub built: store::bucket::Built,
    /// When HTTPS to the deploy service was last tried.
    https_tried: std::sync::Mutex<Option<std::time::Instant>>,
}

impl Node {
    pub fn new(cfg: Config) -> Result<Node, String> {
        let platform = Platform::open(&cfg.platform())?;
        let service = cfg.api.as_deref().map(|api| moved(api.into(), &cfg.data_dir));
        let mut keys = None;
        // dartaotruntime is <sdk>/bin/dartaotruntime; the SDK has a `version` file.
        let sdk = cfg.aot_runtime.parent().and_then(|bin| bin.parent());
        let built = store::bucket::Built {
            dart: sdk.and_then(store::bucket::sdk_version).unwrap_or_default(),
            target: store::bucket::host_target(),
        };
        let catalog: Arc<dyn Catalog> = match &cfg.bucket {
            Some(url) => {
                let secrets = match (&service, &cfg.node_token) {
                    (Some(api), Some(token)) => Some(SecretsClient::new(api.clone(), token)),
                    (None, None) => None,
                    _ => return Err("set both RUNTIME_API and RUNTIME_NODE_TOKEN, or neither".into()),
                };
                let c = BucketCatalog::open(
                    store::blob::open(url)?,
                    cfg.cache_dir.clone(),
                    cfg.default_limits.clone(),
                    built.clone(),
                    secrets,
                )?;
                c.set_removals(platform.clone());
                keys = env_keys(&c, &cfg, &service);
                c.watch(cfg.deploy_poll);
                c
            }
            None => Arc::new(DirCatalog { dir: cfg.apps_dir.clone(), defaults: cfg.default_limits.clone() }),
        };
        let aot = DartAot::new(&cfg)?;
        let app_urls = aot.public_url.clone();
        // Said by the deploy service before this node stopped.
        if let Some(u) = std::fs::read_to_string(apps_url_file(&cfg.data_dir))
            .ok()
            .and_then(|t| store::url::AppUrls::parse(t.trim()).ok())
        {
            *app_urls.write().unwrap() = u;
        }
        let launcher: Box<dyn Launcher> = Box::new(aot);
        let supervisor = Supervisor {
            launcher,
            catalog: catalog.clone(),
            platform,
            socket_dir: cfg.socket_dir.clone(),
            startup_timeout: cfg.startup_timeout,
            stop_grace: cfg.stop_grace,
            maximums: cfg.maximums.clone(),
            idle_timeout: cfg.idle_timeout,
            apps_memory: cfg.apps_memory,
            drain_timeout: cfg.request_timeout,
            pool_max_idle: cfg.pool_max_idle,
            apps_firewall: cfg.apps_firewall.clone(),
            firewall_ready: Default::default(),
            finishing: Default::default(),
            growing: Default::default(),
            max_copies: cfg.max_copies,
            pg: Arc::new(crate::pg::Postgres::new(cfg.pg.clone())),
            extra_copies: cfg.extra_copies,
            stopping: Default::default(),
            paused: Default::default(),
            machine_cpu: Default::default(),
            checks: Default::default(),
        };
        // Paused before it stopped: stay paused, so it serves nothing in
        // the seconds before its first report says so.
        let paused = paused_file(&cfg.data_dir).exists();
        if paused {
            supervisor.paused.store(true, std::sync::atomic::Ordering::SeqCst);
            log(Event::Info, "-", "paused from the console before it stopped: starting no apps until resumed");
        }
        Ok(Node { apps: Registry::new(catalog), supervisor, cfg, app_urls, service, env_keys: keys, router: Default::default(), built, https_tried: Default::default() })
    }

    /// Keeps whether the node is paused in RUNTIME_DATA, for its next start.
    pub fn remember_paused(&self, paused: bool) {
        let f = paused_file(&self.cfg.data_dir);
        let r = if paused { std::fs::create_dir_all(&self.cfg.data_dir).and_then(|_| std::fs::write(&f, "paused\n")) } else { std::fs::remove_file(&f).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) }) };
        if let Err(e) = r {
            log(Event::Warn, "-", format!("{}: {e}", f.display()));
        }
    }
}

fn apps_url_file(data_dir: &std::path::Path) -> std::path::PathBuf {
    data_dir.join("apps-url")
}

impl Node {
    /// The deploy service says where apps are reached now: apps started from
    /// now on get it as `APP_URL`, and so does this node after a restart.
    pub fn set_apps_url(&self, pattern: &str) {
        let Ok(u) = store::url::AppUrls::parse(pattern) else { return };
        if *self.app_urls.read().unwrap() == u {
            return;
        }
        log(Event::Info, "-", format!("apps are reached at {} now (set in the console); running apps get it at their next start", u.pattern()));
        *self.app_urls.write().unwrap() = u;
        let f = apps_url_file(&self.cfg.data_dir);
        if let Err(e) = std::fs::create_dir_all(&self.cfg.data_dir).and_then(|_| std::fs::write(&f, format!("{pattern}\n"))) {
            log(Event::Warn, "-", format!("{}: {e}", f.display()));
        }
    }
}

fn env_key_file(data_dir: &std::path::Path) -> std::path::PathBuf {
    data_dir.join("env-key")
}

/// The key that opens app secrets sealed in the bucket, from the deploy
/// service. Kept in RUNTIME_DATA, so apps with secrets start while the
/// service is down.
pub struct EnvKeys {
    catalog: Arc<BucketCatalog>,
    client: SecretsClient,
    dir: std::path::PathBuf,
    asking: std::sync::atomic::AtomicBool,
}

impl EnvKeys {
    /// The service's key is `id` now: asks for it if this node has another.
    /// Removing a node replaces the key.
    pub fn follow(self: &Arc<EnvKeys>, id: &str) {
        if self.catalog.env_key_id().is_some_and(|have| have != id) {
            log(Event::Info, "-", "the deploy service replaced the env key: getting the new one");
            self.ask();
        }
    }

    /// Asks until the service answers, one asker at a time.
    fn ask(self: &Arc<EnvKeys>) {
        use std::sync::atomic::Ordering;
        if self.asking.swap(true, Ordering::SeqCst) {
            return;
        }
        let me = self.clone();
        std::thread::spawn(move || {
            let mut wait = std::time::Duration::from_secs(2);
            loop {
                match me.client.env_key() {
                    Ok(k) => {
                        if me.catalog.env_key_id() != Some(k.id()) {
                            let file = env_key_file(&me.dir);
                            if let Err(e) = write_private(&me.dir, &file, &format!("{}\n", k.to_hex())) {
                                log(Event::Warn, "-", format!("{}: {e}; the env key is kept in memory only", file.display()));
                            }
                            me.catalog.set_env_key(k);
                        }
                        me.asking.store(false, Ordering::SeqCst);
                        return;
                    }
                    Err(e) => {
                        if me.catalog.env_key_id().is_none() {
                            log(Event::Warn, "-", format!("env key: {e}; apps with secrets get them from the deploy service until it answers"));
                        }
                        std::thread::sleep(wait);
                        wait = (wait * 2).min(std::time::Duration::from_secs(60));
                    }
                }
            }
        });
    }
}

/// The key kept from the last run at once, and then the service's.
fn env_keys(c: &Arc<BucketCatalog>, cfg: &Config, service: &Option<Service>) -> Option<Arc<EnvKeys>> {
    let kept = std::fs::read_to_string(env_key_file(&cfg.data_dir)).ok();
    if let Some(k) = kept.and_then(|t| store::envseal::EnvKey::from_hex(&t).ok()) {
        c.set_env_key(k);
    }
    let (service, token) = (service.clone()?, cfg.node_token.as_ref()?);
    let keys = Arc::new(EnvKeys {
        catalog: c.clone(),
        client: SecretsClient::new(service, token),
        dir: cfg.data_dir.clone(),
        asking: Default::default(),
    });
    keys.ask();
    Some(keys)
}

fn api_url_file(data_dir: &std::path::Path) -> std::path::PathBuf {
    data_dir.join("api-url")
}

/// Where the deploy service is: RUNTIME_API, or the HTTPS address it moved
/// to since (`api-url` holds both, so a changed RUNTIME_API wins).
fn moved(s: Service, data_dir: &std::path::Path) -> Service {
    if let Some((from, to)) = std::fs::read_to_string(api_url_file(data_dir)).ok().as_deref().and_then(|t| t.trim().split_once(' ')) {
        if s.is_plain() && from == s.url() && to.starts_with("https://") {
            s.set(to);
        }
    }
    s
}

impl Node {
    /// For local use: apps are reached at `*.localhost` (or RUNTIME_X_APP
    /// says so). Then a request may name its app with `x-app`, and errors
    /// list the apps and say what went wrong.
    pub fn is_local(&self) -> bool {
        self.cfg.x_app.unwrap_or_else(|| {
            let pattern = self.app_urls.read().unwrap().pattern();
            let host = pattern.split("://").last().unwrap_or_default();
            host.split([':', '/']).next().is_some_and(|h| h.ends_with(".localhost"))
        })
    }

    /// The deploy service has an HTTPS address: a node that joined over
    /// plain HTTP uses it from now on, once it works from here. Blocks.
    pub fn move_to_https(&self, url: &str) {
        let Some(s) = self.service.as_ref().filter(|s| s.is_plain() && url.starts_with("https://")) else { return };
        {
            let mut tried = self.https_tried.lock().unwrap();
            if tried.is_some_and(|at| at.elapsed() < std::time::Duration::from_secs(60)) {
                return;
            }
            *tried = Some(std::time::Instant::now());
        }
        let url = url.trim_end_matches('/');
        let agent: ureq::Agent =
            ureq::Agent::config_builder().timeout_global(Some(std::time::Duration::from_secs(10))).max_redirects(0).build().into();
        match agent.get(format!("{url}/health")).call() {
            Ok(r) if r.status().as_u16() == 200 => {}
            Ok(r) => return log(Event::Warn, "-", format!("staying on {}: {url}/health answered {}", s.url(), r.status())),
            Err(e) => return log(Event::Warn, "-", format!("staying on {}: {url} doesn't work from here: {e}", s.url())),
        }
        let line = format!("{} {url}\n", s.url());
        s.set(url);
        log(Event::Info, "-", format!("the deploy service is at {url} now: using it instead of plain HTTP"));
        let f = api_url_file(&self.cfg.data_dir);
        if let Err(e) = write_private(&self.cfg.data_dir, &f, &line) {
            log(Event::Warn, "-", format!("{}: {e}", f.display()));
        }
    }
}

fn paused_file(data_dir: &std::path::Path) -> std::path::PathBuf {
    data_dir.join("paused")
}

/// Makes `dir` this user's own folder, readable by no one else. One that
/// already exists must be ours and a real folder: in a shared /tmp, someone
/// else could have made it first to take over the apps' sockets.
fn private_dir(dir: &std::path::Path) -> Result<(), String> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    let shown = dir.display();
    match std::fs::DirBuilder::new().mode(0o700).create(dir) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            let m = std::fs::symlink_metadata(dir).map_err(|e| format!("{shown}: {e}"))?;
            if !m.is_dir() || m.uid() != unsafe { libc::geteuid() } {
                return Err(format!("{shown} exists but isn't this user's own folder: remove it, or set RUNTIME_DIRECTORY"));
            }
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).map_err(|e| format!("{shown}: {e}"))
        }
        Err(e) => Err(format!("create {shown}: {e}")),
    }
}

pub async fn run(mut cfg: Config) -> Result<(), String> {
    private_dir(&cfg.socket_dir)?;
    // Real path: sandbox profiles match /private/tmp, not /tmp (macOS).
    cfg.socket_dir = std::fs::canonicalize(&cfg.socket_dir).map_err(|e| format!("{}: {e}", cfg.socket_dir.display()))?;
    let listeners = proxy::bind(&cfg).await?;
    let metrics = match cfg.metrics_listen {
        Some(addr) => Some(tokio::net::TcpListener::bind(addr).await.map_err(|e| format!("RUNTIME_METRICS_LISTEN={addr}: {e}"))?),
        None => None,
    };
    let node = Arc::new(Node::new(cfg)?);
    node.supervisor.pg.listen().await?;
    tokio::spawn(node.supervisor.pg.clone().close_idle());
    node.supervisor.platform.objects.set_deliver(Arc::new(objects::Delivery(Arc::downgrade(&node))));
    banner(&node);
    if !node.supervisor.launcher.isolates() {
        log(
            Event::Warn,
            "-",
            "apps run WITHOUT a sandbox: any app can read the others' secrets and files and reach their kv and databases. \
             Only run apps you trust, or fix the sandbox (RUNTIME_SANDBOX=required refuses to start without one).",
        );
    }

    tokio::spawn({
        let node = node.clone();
        async move { node.supervisor.reap(&node.apps).await }
    });
    tokio::spawn(crate::router::run(node.clone()));
    tokio::spawn(cron::follow(node.clone()));
    tokio::spawn(stats::report(node.clone()));
    let mut reporting = None;
    if let (Some(api), Some(token)) = (node.service.clone(), node.cfg.node_token.clone()) {
        tokio::spawn(work::run(node.clone(), api.clone(), token.clone()));
        if node.supervisor.platform.kv.link().managed() {
            tokio::spawn(peers::follow(node.clone(), api.clone(), token.clone()));
        }
        let (stop, stopped) = tokio::sync::oneshot::channel();
        reporting = Some((stop, tokio::spawn(report::run(node.clone(), api, token, stopped))));
    }
    if let Some(l) = metrics {
        tokio::spawn(metrics::serve(node.clone(), l));
    }
    proxy::serve(node.clone(), listeners);

    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .map_err(|e| format!("signal handler: {e}"))?;
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = term.recv() => {}
    }
    log::blank();
    log(Event::Info, "-", "shutting down");
    // Requests at other nodes end there; this one only passes their answers on.
    tokio::join!(node.supervisor.shutdown(&node.apps), node.router.finish(crate::apps::supervisor::SHUTDOWN_DRAIN));
    // Durable objects' WebSockets: clients reconnect to whoever runs them next.
    node.supervisor.platform.objects.sockets.close_all(1001, "the server is restarting");
    // Ship what's left and let other nodes have the cells right away.
    let kv = node.supervisor.platform.kv.clone();
    let _ = tokio::task::spawn_blocking(move || kv.close_all()).await;
    if let Some((stop, reports)) = reporting {
        let _ = stop.send(());
        if tokio::time::timeout(LAST_REPORT, reports).await.is_err() {
            log(Event::Warn, "-", "the deploy service doesn't answer: the last requests and output aren't in the console");
        }
    }
    log::flush();
    Ok(())
}

fn banner(node: &Node) {
    let cfg = &node.cfg;
    let shown = cfg.listen.clone().unwrap_or_else(|| format!("localhost:{}", cfg.port));
    log(Event::Info, "-", format!("listening on http://{shown}  (try: curl hello.{shown}/)"));
    for line in node.supervisor.launcher.describe() {
        cont(line);
    }
    let l = &cfg.default_limits;
    let opt = |v: Option<String>| v.unwrap_or_else(|| "none".into());
    cont(format!(
        "limits   mem {}, cpu {}, open files {}, processes {}, disk {}, network {}, subprocess {} (per app: {})",
        opt(l.memory.map(crate::telemetry::format::mb)),
        opt(l.cpu.map(|c| c.to_string())),
        opt(l.open_files.map(|c| c.to_string())),
        opt(l.processes.map(|c| c.to_string())),
        opt(l.disk.map(crate::telemetry::format::mb)),
        if l.network { "on" } else { "off" },
        if l.subprocess { "on" } else { "off" },
        if cfg.bucket.is_some() { "dod deploy --settings" } else { "apps/<name>.toml" },
    ));
    if cfg.maximums != Default::default() {
        let m = &cfg.maximums;
        cont(format!(
            "maximum  mem {}, cpu {}, open files {}, processes {}, disk {}, bandwidth {} a second, whatever an app's settings say",
            opt(m.memory.map(crate::telemetry::format::mb)),
            opt(m.cpu.map(|c| c.to_string())),
            opt(m.open_files.map(|c| c.to_string())),
            opt(m.processes.map(|c| c.to_string())),
            opt(m.disk.map(crate::telemetry::format::mb)),
            opt(m.bandwidth.map(crate::telemetry::format::mb)),
        ));
    }
    cont(format!(
        "timeouts idle {}s, startup {}s, request {}s; stats every {}s",
        cfg.idle_timeout.as_secs_f64(),
        cfg.startup_timeout.as_secs_f64(),
        cfg.request_timeout.as_secs_f64(),
        cfg.stats_interval.as_secs_f64()
    ));
    cont(match cfg.apps_memory {
        Some(b) => format!("memory   apps may use {} together; over it, idle apps stop early", crate::telemetry::format::mb(b)),
        None => "memory   no budget for apps together (RUNTIME_APPS_MEMORY=none)".to_string(),
    });
    cont(format!(
        "copies   up to {} per busy app, {} extra in all; over {} requests in flight per copy, 503",
        cfg.max_copies, cfg.extra_copies, cfg.max_in_flight
    ));
    let pg = &cfg.pg;
    cont(format!(
        "postgres pools of up to {} connections per app and database{}; {}",
        pg.max_connections,
        match node.supervisor.pg.tcp_addr() {
            Some(a) => format!(", on a socket per app and {a}"),
            None => ", on a socket per app".into(),
        },
        if pg.allow_private { "private addresses allowed" } else { "private addresses refused (RUNTIME_PG_ALLOW_PRIVATE)" },
    ));
    cont(format!(
        "request log {}; up to {} spare connections per app",
        cfg.req_log.describe(),
        cfg.pool_max_idle
    ));
    let names = node.apps.available();
    let shown = if names.is_empty() { "none yet".to_string() } else { names.join(", ") };
    match &cfg.bucket {
        Some(_) => log(
            Event::Info,
            "-",
            format!(
                "apps in {}: {shown}  ({}; builds cached in {})",
                node.apps.catalog.describe(),
                match &cfg.api {
                    Some(api) => format!("told of deploys by {api}, full check every 5 min"),
                    None => format!("checked every {}s", cfg.deploy_poll.as_secs_f64()),
                },
                cfg.cache_dir.display()
            ),
        ),
        None => log(Event::Info, "-", format!("apps in {}: {shown}", node.apps.catalog.describe())),
    }
    if cfg.bucket.is_some() {
        let kept = env_key_file(&cfg.data_dir).exists();
        let secrets = match (&cfg.api, kept) {
            (_, true) => "secrets sealed in the bucket, opened with the env key in RUNTIME_DATA".to_string(),
            (Some(api), false) => format!("secrets from {api} until it gives this node the env key for the bucket's"),
            (None, false) => "no RUNTIME_API and no env key: apps with secrets (dod env) won't start here".into(),
        };
        log(Event::Info, "-", secrets);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembers_where_the_service_moved() {
        let dir = std::env::temp_dir().join(format!("runtime-api-url-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let at = |api: &str| moved(Service::from(api), &dir).url();
        assert_eq!(at("http://203.0.113.7/"), "http://203.0.113.7");
        std::fs::write(api_url_file(&dir), "http://203.0.113.7 https://deploy.example.com\n").unwrap();
        assert_eq!(at("http://203.0.113.7/"), "https://deploy.example.com");
        // RUNTIME_API was changed since.
        assert_eq!(at("http://203.0.113.8"), "http://203.0.113.8");
        assert_eq!(at("https://other.example.com"), "https://other.example.com");
        // Never back to plain HTTP.
        std::fs::write(api_url_file(&dir), "http://203.0.113.7 http://198.51.100.1\n").unwrap();
        assert_eq!(at("http://203.0.113.7"), "http://203.0.113.7");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
