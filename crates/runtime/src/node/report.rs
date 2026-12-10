//! What this node tells the deploy service (`POST /v1/node/report`) every
//! couple of seconds, when it has one (`RUNTIME_API` and
//! `RUNTIME_NODE_TOKEN`): each app's state, CPU and memory, the per-minute
//! request summaries that finished, and live-log requests of the apps
//! someone watches. The answer says which apps are watched; while any is,
//! the node reports every second.

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

use super::Node;
use crate::telemetry::log::{log, Event};
use crate::telemetry::{history, minutes, recent};

const EVERY: Duration = Duration::from_secs(2);
/// While someone watches live logs.
const WATCHED_EVERY: Duration = Duration::from_secs(1);

#[derive(Serialize)]
struct Report {
    /// Cores on this node (CPU % is per core: 200% = two cores).
    cores: usize,
    /// The platform builds must be made for (`linux-x64`), so `dod deploy`
    /// can build for it from another machine.
    target: String,
    /// The Dart version apps run with; builds must be made with it.
    dart: String,
    idle_timeout_secs: u64,
    apps: Vec<AppReport>,
    /// Live-log requests of watched apps since the last report, oldest first.
    requests: HashMap<String, Vec<recent::Request>>,
    /// Per-minute summaries that finished since the last report.
    minutes: Vec<minutes::Minute>,
    /// The request log: every request since the last report, no headers.
    logs: Vec<recent::Request>,
    /// Requests left out of `logs` (more than the node keeps between reports).
    logs_dropped: u64,
    kv: KvInfo,
    /// This node's release (`v0.4.0`).
    version: &'static str,
    /// Paused by an admin: its apps are stopped.
    paused: bool,
}

#[derive(Serialize)]
struct KvInfo {
    /// Writes allowed per app per month; null for no limit.
    write_limit: Option<u64>,
}

/// The deploy service's answer.
#[derive(Deserialize, Default)]
struct Answer {
    /// Apps whose live logs someone is watching now.
    #[serde(default)]
    watch: Vec<String>,
    /// An admin paused this node (in the console).
    #[serde(default)]
    paused: bool,
    /// Where apps are reached now, with `{app}`.
    #[serde(default)]
    apps_url: Option<String>,
}

#[derive(Serialize)]
struct AppReport {
    name: String,
    /// `serving` (requests in flight), `idle` (running, waiting) or `stopped`.
    state: &'static str,
    version: Option<String>,
    pid: Option<u32>,
    uptime_secs: Option<u64>,
    cpu_percent: Option<f32>,
    mem_bytes: Option<u64>,
    mem_limit_bytes: Option<u64>,
    in_flight: usize,
    /// Copies running (more than one while one isn't enough).
    copies: usize,
    /// Since the last request ended.
    idle_secs: u64,
    /// Its own idle timeout, when running.
    idle_timeout_secs: Option<u64>,
    /// Counted since this node started.
    requests: u64,
    starts: u64,
    crashes: u64,
    /// Stopped before the idle timeout to free memory.
    early_stops: u64,
    /// kv and durable object writes this month (UTC) in the cells this node
    /// knows, against the monthly limit.
    kv_writes: u64,
    /// WebSockets the app serves itself, open now.
    ws_open: u64,
    /// Requests answered 503 because every copy was at `max_in_flight`.
    shed: u64,
    /// Its durable objects' WebSockets held by this node, per binding.
    object_sockets: std::collections::BTreeMap<String, u64>,
}

pub async fn run(node: Arc<Node>, api: String, token: String) {
    let url = format!("{}/v1/node/report", api.trim_end_matches('/'));
    let auth = format!("Bearer {token}");
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(5)))
        .build()
        .into();
    let mut sys = System::new();
    let kind = ProcessRefreshKind::nothing().with_cpu().with_memory();
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, kind);
    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
    let target = store::bucket::host_target();
    // dartaotruntime is <sdk>/bin/dartaotruntime; the SDK has a `version` file.
    let dart = node.cfg.aot_runtime.parent().and_then(|bin| bin.parent()).and_then(store::bucket::sdk_version).unwrap_or_default();
    let mut sent_up_to = 0u64;
    let mut failing = false;
    loop {
        tokio::time::sleep(if recent::any_watched() { WATCHED_EVERY } else { EVERY }).await;
        let apps = node.apps.all();
        // Reads the cells' counts from disk: off the async threads.
        let kv_writes: std::collections::HashMap<String, u64> = {
            let (kv, names) = (node.supervisor.platform.kv.clone(), apps.iter().map(|a| a.name().to_string()).collect::<Vec<_>>());
            tokio::task::spawn_blocking(move || {
                let month = crate::platform::kv::month(crate::platform::kv::now_ms());
                names.into_iter().map(|n| (kv.known_writes(&n, &month, true), n)).map(|(w, n)| (n, w)).collect()
            })
            .await
            .unwrap_or_default()
        };
        let pids: Vec<Pid> = apps.iter().flat_map(|a| a.instances()).map(|i| Pid::from_u32(i.pid)).collect();
        sys.refresh_processes_specifics(ProcessesToUpdate::Some(&pids), true, kind);
        let report = Report {
            cores,
            target: target.clone(),
            dart: dart.clone(),
            idle_timeout_secs: node.cfg.idle_timeout.as_secs(),
            apps: apps
                .iter()
                .map(|a| {
                    let all = a.instances();
                    let i = all.first().cloned();
                    // All copies together.
                    let usage = all
                        .iter()
                        .filter_map(|i| sys.process(Pid::from_u32(i.pid)))
                        .map(|p| (p.cpu_usage(), p.memory()))
                        .reduce(|(c1, m1), (c2, m2)| (c1 + c2, m1 + m2));
                    // For the CPU and memory charts.
                    if let Some((cpu, mem)) = usage {
                        minutes::sample(a.name(), cpu, mem);
                    }
                    let in_flight = a.in_flight();
                    AppReport {
                        name: a.name().to_string(),
                        state: match (&i, in_flight) {
                            (None, _) => "stopped",
                            (Some(_), 0) => "idle",
                            _ => "serving",
                        },
                        version: i.as_ref().and_then(|i| i.spec.version.clone()),
                        pid: i.as_ref().map(|i| i.pid),
                        uptime_secs: i.as_ref().map(|i| i.started.elapsed().as_secs()),
                        cpu_percent: usage.map(|(c, _)| c),
                        mem_bytes: usage.map(|(_, m)| m),
                        // For all copies together, like mem_bytes.
                        mem_limit_bytes: i.as_ref().and_then(|i| i.spec.limits.memory).map(|m| m * all.len() as u64),
                        in_flight,
                        copies: all.len(),
                        idle_secs: a.idle_for().as_secs(),
                        idle_timeout_secs: i.as_ref().map(|i| node.supervisor.idle_timeout_for(&i.spec).as_secs()),
                        requests: a.counters.requests.load(Ordering::Relaxed),
                        starts: a.counters.starts.load(Ordering::Relaxed),
                        crashes: a.counters.crashes.load(Ordering::Relaxed),
                        early_stops: a.counters.early_stops.load(Ordering::Relaxed),
                        kv_writes: kv_writes.get(a.name()).copied().unwrap_or(0),
                        ws_open: a.counters.ws_open.load(Ordering::Relaxed),
                        shed: a.counters.shed.load(Ordering::Relaxed),
                        object_sockets: node.supervisor.platform.objects.sockets.by_binding(a.name()),
                    }
                })
                .collect(),
            requests: recent::since(sent_up_to),
            minutes: minutes::take_finished(),
            logs: Vec::new(),
            logs_dropped: 0,
            kv: KvInfo { write_limit: node.cfg.kv_write_limit },
            version: store::VERSION,
            paused: node.supervisor.paused.load(Ordering::SeqCst),
        };
        let mut report = report;
        (report.logs, report.logs_dropped) = history::take();
        let newest = report.requests.values().flatten().map(|r| r.seq).max();
        let (agent, url, auth) = (agent.clone(), url.clone(), auth.clone());
        let sent = tokio::task::spawn_blocking(move || {
            let resp = agent.post(&url).header("authorization", &auth).send_json(&report);
            match resp {
                Ok(mut r) if r.status().is_success() => Ok(r.body_mut().read_json::<Answer>().unwrap_or_default()),
                Ok(r) => Err((format!("{url} answered {}", r.status()), report.minutes, report.logs)),
                Err(e) => Err((format!("cannot reach {url}: {e}"), report.minutes, report.logs)),
            }
        })
        .await
        .unwrap_or_else(|e| Err((e.to_string(), Vec::new(), Vec::new())));
        let sent = match sent {
            Ok(answer) => {
                recent::set_watched(answer.watch);
                if let Some(u) = &answer.apps_url {
                    node.set_apps_url(u);
                }
                let now = node.supervisor.paused.load(Ordering::SeqCst);
                if answer.paused && !now {
                    log(Event::Info, "-", "paused from the console: stopping every app, starting none");
                    node.remember_paused(true);
                    let n = node.clone();
                    tokio::spawn(async move { n.supervisor.pause(&n.apps).await });
                } else if !answer.paused && now {
                    log(Event::Info, "-", "resumed from the console: apps start on their next request");
                    node.remember_paused(false);
                    node.supervisor.resume();
                }
                Ok(())
            }
            // The minutes wait for the next report; live logs are just lost.
            Err((e, unsent, logs)) => {
                minutes::put_back(unsent);
                history::put_back(logs);
                Err(e)
            }
        };
        match sent {
            Ok(()) => {
                if let Some(n) = newest {
                    sent_up_to = n;
                }
                if failing {
                    log(Event::Info, "-", "reporting to the deploy service again");
                }
                failing = false;
            }
            // Once per outage, not every two seconds; the requests wait.
            Err(e) if !failing => {
                log(Event::Info, "-", format!("can't report to the deploy service: {e}"));
                failing = true;
            }
            Err(_) => {}
        }
    }
}
