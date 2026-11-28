//! One node: the registry, the supervisor, and the proxy, run together until
//! SIGINT/SIGTERM.
//!
//! On several machines, each would run a node like this one and report its
//! load (the numbers in [`stats`]) to a control plane; a router in front would
//! send each app's traffic to a node that runs it, or ask one to start it.

pub mod stats;

use std::sync::Arc;

use crate::apps::{Registry, Supervisor};
use crate::catalog::{Catalog, DirCatalog};
use crate::config::Config;
use crate::launcher::{DartAot, Launcher};
use crate::proxy;
use crate::telemetry::log::{self, cont, log, Event};

pub struct Node {
    pub cfg: Config,
    pub apps: Registry,
    pub supervisor: Supervisor,
}

impl Node {
    pub fn new(cfg: Config) -> Result<Node, String> {
        let catalog: Arc<dyn Catalog> =
            Arc::new(DirCatalog { dir: cfg.apps_dir.clone(), defaults: cfg.default_limits.clone() });
        let launcher: Box<dyn Launcher> = Box::new(DartAot::new(&cfg)?);
        let supervisor = Supervisor {
            launcher,
            catalog: catalog.clone(),
            socket_dir: cfg.socket_dir.clone(),
            startup_timeout: cfg.startup_timeout,
            stop_grace: cfg.stop_grace,
            idle_timeout: cfg.idle_timeout,
            pool_max_idle: cfg.pool_max_idle,
        };
        Ok(Node { apps: Registry::new(catalog), supervisor, cfg })
    }
}

pub async fn run(mut cfg: Config) -> Result<(), String> {
    std::fs::create_dir_all(&cfg.socket_dir).map_err(|e| format!("create {}: {e}", cfg.socket_dir.display()))?;
    // Real path: sandbox profiles match /private/tmp, not /tmp (macOS).
    cfg.socket_dir = std::fs::canonicalize(&cfg.socket_dir).map_err(|e| format!("{}: {e}", cfg.socket_dir.display()))?;
    let listeners = proxy::bind(&cfg).await?;
    let node = Arc::new(Node::new(cfg)?);
    banner(&node);

    tokio::spawn({
        let node = node.clone();
        async move { node.supervisor.reap(&node.apps).await }
    });
    tokio::spawn(stats::report(node.clone()));
    proxy::serve(node.clone(), listeners);

    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .map_err(|e| format!("signal handler: {e}"))?;
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = term.recv() => {}
    }
    log::blank();
    log(Event::Info, "-", "shutting down");
    node.supervisor.shutdown(&node.apps).await;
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
        "limits   mem {}, cpu {}, open files {}, processes {}, network {}, subprocess {} (per app: apps/<name>.toml)",
        opt(l.memory.map(crate::telemetry::format::mb)),
        opt(l.cpu.map(|c| c.to_string())),
        opt(l.open_files.map(|c| c.to_string())),
        opt(l.processes.map(|c| c.to_string())),
        if l.network { "on" } else { "off" },
        if l.subprocess { "on" } else { "off" },
    ));
    cont(format!(
        "timeouts idle {}s, startup {}s, request {}s; stats every {}s",
        cfg.idle_timeout.as_secs_f64(),
        cfg.startup_timeout.as_secs_f64(),
        cfg.request_timeout.as_secs_f64(),
        cfg.stats_interval.as_secs_f64()
    ));
    cont(format!(
        "request log {}; up to {} spare connections per app",
        cfg.req_log.describe(),
        cfg.pool_max_idle
    ));
    log(
        Event::Info,
        "-",
        format!("apps in {}: {}", node.apps.catalog.describe(), node.apps.available().join(", ")),
    );
}
