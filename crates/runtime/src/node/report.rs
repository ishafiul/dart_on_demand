//! What this node tells the deploy service (`POST /v1/node/report`) every
//! couple of seconds, when it has one (`RUNTIME_API` and
//! `RUNTIME_NODE_TOKEN`): each app's state, CPU and memory, the per-minute
//! request summaries that finished, and live-log requests of the apps
//! someone watches. The answer says which apps are watched; while any is,
//! the node reports every second.

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
use tokio::sync::oneshot;

use super::Node;
use crate::apps::crashes::Crashing;
use crate::catalog::secrets::Service;
use crate::telemetry::log::{log, Event};
use crate::telemetry::{history, minutes, output, recent};

const EVERY: Duration = Duration::from_secs(2);
/// While someone watches live logs.
const WATCHED_EVERY: Duration = Duration::from_secs(1);
/// How long a stopping node waits before it tries its last report again.
const LAST_EVERY: Duration = Duration::from_millis(500);
/// While more waits than fits in one report.
const BEHIND_EVERY: Duration = Duration::from_millis(100);
/// Most bytes of request log in one report (a quarter as many of minutes,
/// half as many of live logs and of apps' output), so the deploy service never refuses a report
/// for its size. Halved after each failure, down to none: the apps' states
/// get through whatever is wrong with the rest.
const MAX_LOGS: usize = 1 << 20;
const MIN_LOGS: usize = 64 << 10;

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
    /// What apps printed since the last report, and their starts, stops and
    /// crashes, oldest first.
    output: Vec<output::Line>,
    kv: KvInfo,
    queues: QueueInfo,
    /// This node's release (`v0.4.0`).
    version: &'static str,
    /// Paused by an admin: its apps are stopped.
    paused: bool,
    /// It calls the deploy service over plain HTTP, from another machine.
    plain_http: bool,
    /// It serves apps on more than its own machine's loopback address.
    open_port: bool,
    /// It updates itself when told (RUNTIME_UPDATE_FILE).
    can_update: bool,
    /// How its last update went, from the update unit.
    update_status: Option<String>,
    /// Another one each time the node starts: its counts begin at 0 then, and
    /// the deploy service adds them to what it has.
    run: String,
    /// The node is stopping: this is its last report.
    last: bool,
    /// How the other nodes reach this one, and whether it reaches them.
    link: Option<crate::platform::link::Status>,
}

#[derive(Serialize)]
struct KvInfo {
    /// Writes allowed per app per month; null for no limit.
    write_limit: Option<u64>,
}

#[derive(Serialize)]
struct QueueInfo {
    /// Messages an app may send per month; null for no limit.
    limit: Option<u64>,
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
    /// Apps whose team can store no more, and those whose team used its kv
    /// writes for the month.
    #[serde(default)]
    full: Vec<String>,
    #[serde(default)]
    no_writes: Vec<String>,
    /// Where apps are reached now, with `{app}`.
    #[serde(default)]
    apps_url: Option<String>,
    /// The deploy service's HTTPS address, once it has one.
    #[serde(default)]
    api_url: Option<String>,
    /// Which env key opens the sealed secrets now ([`store::envseal::EnvKey::id`]).
    #[serde(default)]
    env_key: Option<String>,
    /// Update to this release, and that request's id.
    #[serde(default)]
    update_to: Option<String>,
    #[serde(default)]
    update_id: Option<String>,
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
    /// Set while it keeps crashing.
    crashing: Option<Crashing>,
    /// Stopped before the idle timeout to free memory.
    early_stops: u64,
    /// kv and durable object writes this month (UTC) in the cells this node
    /// knows, against the monthly limit.
    kv_writes: u64,
    /// Messages it sent this month (UTC) to the queues this node has.
    queue_sent: u64,
    /// Bytes its kv stores, durable objects and queues take in those cells.
    stored_bytes: u64,
    /// WebSockets the app serves itself, open now.
    ws_open: u64,
    /// Requests answered 503 because every copy was at `max_in_flight`.
    shed: u64,
    /// Its durable objects' WebSockets held by this node, per binding.
    object_sockets: std::collections::BTreeMap<String, u64>,
}

/// Reports until `stop`, and then what's left: the requests of the minute
/// that isn't over, the log and what apps printed as they stopped.
pub async fn run(node: Arc<Node>, api: Service, token: String, mut stop: oneshot::Receiver<()>) {
    output::keep();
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
    let mut max_logs = MAX_LOGS;
    let mut behind = false;
    let run = crate::proxy::reqlog::unique_id();
    let mut stopping = false;
    let mut kept: HashMap<String, (u64, u64)> = HashMap::new();
    loop {
        let wait = tokio::time::sleep(match recent::any_watched() {
            _ if behind => BEHIND_EVERY,
            _ if stopping => LAST_EVERY,
            true => WATCHED_EVERY,
            false => EVERY,
        });
        tokio::select! {
            _ = wait => {}
            _ = &mut stop, if !stopping => stopping = true,
        }
        if stopping {
            minutes::finish();
        }
        let apps = node.apps.all();
        // Reads the cells' counts from disk: off the async threads.
        // A stopping node closed them: it says what it said before.
        if !stopping {
            let (kv, names) = (node.supervisor.platform.kv.clone(), apps.iter().map(|a| a.name().to_string()).collect::<Vec<_>>());
            kept = tokio::task::spawn_blocking(move || {
                let month = crate::platform::kv::month(crate::platform::kv::now_ms());
                names
                    .into_iter()
                    .map(|n| {
                        let writes = kv.known_writes(&n, &month, true);
                        let bytes = kv.stored(&n);
                        (n, (writes, bytes))
                    })
                    .collect()
            })
            .await
            .unwrap_or_default();
        }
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
                        crashing: a.crashed.lock().unwrap().report(Instant::now(), i.as_ref().map(|i| i.started.elapsed())),
                        early_stops: a.counters.early_stops.load(Ordering::Relaxed),
                        kv_writes: kept.get(a.name()).map_or(0, |k| k.0),
                        queue_sent: node.supervisor.platform.objects.queue_sent(a.name()),
                        stored_bytes: kept.get(a.name()).map_or(0, |k| k.1),
                        ws_open: a.counters.ws_open.load(Ordering::Relaxed),
                        shed: a.counters.shed.load(Ordering::Relaxed),
                        object_sockets: node.supervisor.platform.objects.sockets.by_binding(a.name()),
                    }
                })
                .collect(),
            requests: recent::since(sent_up_to, max_logs / 2),
            minutes: minutes::take_finished(max_logs / 4),
            logs: Vec::new(),
            logs_dropped: 0,
            output: output::take(max_logs / 2),
            kv: KvInfo { write_limit: node.cfg.kv_write_limit },
            queues: QueueInfo { limit: node.cfg.queue_limit },
            version: store::VERSION,
            paused: node.supervisor.paused.load(Ordering::SeqCst),
            plain_http: api.is_plain(),
            open_port: node.cfg.listen.as_deref().is_some_and(|l| !l.starts_with("127.") && !l.starts_with("[::1]") && !l.starts_with("localhost:")),
            can_update: node.cfg.update_file.is_some(),
            update_status: node.cfg.update_file.as_deref().and_then(update_status),
            run: run.clone(),
            last: stopping,
            link: node.supervisor.platform.kv.link().status(node.supervisor.platform.kv.node()),
        };
        let mut report = report;
        (report.logs, report.logs_dropped) = history::take(max_logs);
        let newest = report.requests.values().flatten().map(|r| r.seq).max();
        let (agent, url, auth) = (agent.clone(), format!("{}/v1/node/report", api.url()), auth.clone());
        let sent = tokio::task::spawn_blocking(move || {
            let resp = agent.post(&url).header("authorization", &auth).send_json(&report);
            match resp {
                Ok(mut r) if r.status().is_success() => Ok(r.body_mut().read_json::<Answer>().unwrap_or_default()),
                Ok(r) => Err((format!("{url} answered {}", r.status()), report.minutes, report.logs, report.output)),
                Err(e) => Err((format!("cannot reach {url}: {e}"), report.minutes, report.logs, report.output)),
            }
        })
        .await
        .unwrap_or_else(|e| Err((e.to_string(), Vec::new(), Vec::new(), Vec::new())));
        let sent = match sent {
            // What it asks for is for the next one to start.
            Ok(_) if stopping => Ok(()),
            Ok(answer) => {
                recent::set_watched(answer.watch);
                node.supervisor.platform.kv.hold(answer.full, answer.no_writes);
                if let Some(u) = &answer.apps_url {
                    node.set_apps_url(u);
                }
                if let (Some(keys), Some(id)) = (&node.env_keys, &answer.env_key) {
                    keys.follow(id);
                }
                if let Some(u) = answer.api_url.filter(|_| api.is_plain()) {
                    let n = node.clone();
                    let _ = tokio::task::spawn_blocking(move || n.move_to_https(&u)).await;
                }
                if let (Some(v), Some(id), Some(file)) = (&answer.update_to, &answer.update_id, &node.cfg.update_file) {
                    request_update(file, v, id);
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
            Err((e, unsent, logs, printed)) => {
                minutes::put_back(unsent);
                history::put_back(logs);
                output::put_back(printed);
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
                max_logs = (max_logs * 2).clamp(MIN_LOGS, MAX_LOGS);
                behind = history::any() || output::any() || (stopping && minutes::any());
                if stopping && !behind {
                    return;
                }
            }
            // Logged once per outage, not every two seconds; the requests wait.
            Err(e) => {
                if !failing {
                    log(Event::Info, "-", format!("can't report to the deploy service: {e}"));
                }
                failing = true;
                behind = false;
                max_logs = if max_logs > MIN_LOGS { max_logs / 2 } else { 0 };
            }
        }
    }
}

/// The update unit's word on the last update, kept next to the request
/// file (`update-status`): `updating v0.4.0`, `updated v0.4.0` or
/// `failed v0.4.0: <why>`.
fn update_status(request: &std::path::Path) -> Option<String> {
    let text = std::fs::read_to_string(request.with_file_name("update-status")).ok()?;
    let line = text.lines().next()?.trim();
    (!line.is_empty()).then(|| line.chars().take(300).collect())
}

/// Asks the update unit to install `version`, once per request: written
/// only when it's a new one, since writing it is what starts the unit.
fn request_update(file: &std::path::Path, version: &str, id: &str) {
    let want = format!("{version} {id}\n");
    if std::fs::read_to_string(file).is_ok_and(|have| have == want) {
        return;
    }
    match std::fs::write(file, &want) {
        Ok(()) => log(Event::Info, "-", format!("updating to {version}, as asked in the console: the installer runs now, then this node restarts")),
        Err(e) => log(Event::Warn, "-", format!("can't ask for the update to {version}: {}: {e}", file.display())),
    }
}

#[cfg(test)]
mod update_tests {
    use super::*;

    #[test]
    fn asks_once_per_request_and_reads_the_status() {
        let dir = std::env::temp_dir().join(format!("dod-update-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("update-request");
        request_update(&file, "v0.4.0", "t1");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "v0.4.0 t1\n");
        let written = std::fs::metadata(&file).unwrap().modified().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        request_update(&file, "v0.4.0", "t1");
        assert_eq!(std::fs::metadata(&file).unwrap().modified().unwrap(), written, "the same request isn't written again");
        request_update(&file, "v0.4.0", "t2");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "v0.4.0 t2\n", "started again: asked again");

        assert_eq!(update_status(&file), None);
        std::fs::write(dir.join("update-status"), "failed v0.4.0: no network\nmore\n").unwrap();
        assert_eq!(update_status(&file).as_deref(), Some("failed v0.4.0: no network"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
