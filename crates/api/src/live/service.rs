use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, RwLock};

use chrono::{DateTime, Utc};
use sea_orm::sea_query::OnConflict;
use sea_orm::{ColumnTrait, Condition, DatabaseConnection, EntityTrait, QueryFilter, QueryOrder, QuerySelect, Set};
use tokio::sync::broadcast;

use super::counts::Counts;
use super::model::{
    AppLive, AppReport, AppStats, LogPage, LoggedRequest, MinuteReport, NodeApp, NodeReport, OutputPage, PathCount, Platform,
    PlatformBuild, RequestDto, StatsPoint, StatsTotals, LATENCY_BUCKETS_MS,
};
use super::output::{self, OutputQuery};
use crate::apps::AppService;
use crate::auth::AuthUser;
use crate::entity::{app_minute, request_log};
use crate::error::{ApiError, ApiResult};

/// A node that hasn't reported for this long no longer counts.
const STALE_SECS: i64 = 15;
/// A node's platform counts this long after its last report. Longer than
/// [`STALE_SECS`]: a node that restarts for an update still decides what
/// the next build is made for.
const PLATFORM_SECS: i64 = 600;
/// What a node said about an app is dropped this long after: the app or the
/// node is gone. Until then its KV writes count towards the month.
const KEEP_SEEN_SECS: i64 = 24 * 3600;
/// Per-minute summaries are kept this long, and logs unless `API_KEEP_LOGS`
/// says otherwise.
const KEEP_MINUTES_SECS: i64 = 7 * 24 * 3600;

/// A node's newest report of one app.
struct Seen {
    at: DateTime<Utc>,
    idle_timeout_secs: u64,
    app: AppReport,
}

#[derive(Clone)]
pub struct LiveService {
    db: DatabaseConnection,
    /// app -> node -> what it last said about the app.
    seen: Arc<RwLock<HashMap<String, HashMap<String, Seen>>>>,
    /// Live logs: each watched app's channel; its receivers are the watchers.
    watchers: Arc<Mutex<HashMap<String, broadcast::Sender<RequestDto>>>>,
    /// What each app had in all, over restarts.
    counts: Counts,
    pruned: Arc<Mutex<Option<DateTime<Utc>>>>,
    /// How long the request log and apps' output are kept.
    keep_logs_secs: i64,
    apps: AppService,
    /// The kv write limit the last reporting node uses.
    kv_limit: Arc<Mutex<Option<Option<u64>>>>,
    /// The same for messages sent to queues.
    queue_limit: Arc<Mutex<Option<Option<u64>>>>,
    /// node -> when it last reported, its platform and Dart version.
    platforms: Arc<Mutex<HashMap<String, NodePlatform>>>,
    /// node -> its last report, for the fleet page.
    nodes: Arc<Mutex<HashMap<String, crate::nodes::model::NodeLive>>>,
}

/// When a node last reported, its platform (`linux-x64`) and Dart version.
type NodePlatform = (DateTime<Utc>, String, String);

/// One console watching an app's live logs. Dropping it (the page closed,
/// reloaded, or the stream ended) stops it.
pub struct Watching {
    pub rx: broadcast::Receiver<RequestDto>,
    app: String,
    watchers: Arc<Mutex<HashMap<String, broadcast::Sender<RequestDto>>>>,
}

impl Watching {
    /// The app's id.
    pub fn app(&self) -> &str {
        &self.app
    }
}

impl Drop for Watching {
    fn drop(&mut self) {
        let mut w = self.watchers.lock().unwrap();
        // This receiver is still counted while we're here.
        if w.get(&self.app).is_some_and(|tx| tx.receiver_count() <= 1) {
            w.remove(&self.app);
        }
    }
}

impl LiveService {
    pub fn new(db: DatabaseConnection, apps: AppService) -> LiveService {
        LiveService { db, seen: Default::default(), watchers: Default::default(), counts: Default::default(), pruned: Default::default(), keep_logs_secs: KEEP_MINUTES_SECS, apps, kv_limit: Default::default(), queue_limit: Default::default(), platforms: Default::default(), nodes: Default::default() }
    }

    /// Keeps the request log and apps' output for `days`.
    pub fn keep_logs(mut self, days: u32) -> LiveService {
        self.keep_logs_secs = i64::from(days) * 24 * 3600;
        self
    }

    /// Reads the apps' counts from before this service started.
    pub async fn load(&self) -> ApiResult<()> {
        self.counts.load(&self.db).await
    }

    /// Stores the apps' counts now: this service is stopping.
    pub async fn save_counts(&self) -> ApiResult<()> {
        self.counts.save(&self.db, Utc::now(), true).await
    }

    /// Keeps a node's report; answers with the apps whose live logs are
    /// watched.
    pub async fn ingest(&self, node: &str, r: NodeReport) -> ApiResult<Vec<String>> {
        let now = Utc::now();
        self.load().await?;
        self.counts.add(node, &r.run, &r.apps, now);
        if let Some(kv) = &r.kv {
            *self.kv_limit.lock().unwrap() = Some(kv.write_limit);
        }
        if let Some(q) = &r.queues {
            *self.queue_limit.lock().unwrap() = Some(q.limit);
        }
        if !r.target.is_empty() {
            self.platforms.lock().unwrap().insert(node.to_string(), (now, r.target.clone(), r.dart.clone()));
        }
        let live = crate::nodes::model::NodeLive {
            reported_at: now,
            online: true,
            version: r.version.clone(),
            target: r.target.clone(),
            dart: r.dart.clone(),
            cores: r.cores,
            apps: r.apps.len() as u32,
            apps_running: r.apps.iter().filter(|a| a.state != "stopped").count() as u32,
            cpu_percent: r.apps.iter().filter_map(|a| a.cpu_percent).sum(),
            mem_bytes: r.apps.iter().filter_map(|a| a.mem_bytes).sum(),
            paused: r.paused,
            plain_http: r.plain_http,
            open_port: r.open_port,
            can_update: r.can_update,
            update_status: r.update_status.clone(),
            link: r.link.map(|l| crate::nodes::links::NodeLink { by_hand: l.key.is_none(), problem: l.problem, peers: l.peers }),
        };
        self.nodes.lock().unwrap().insert(node.to_string(), live);
        {
            let mut s = self.seen.write().unwrap();
            for a in r.apps {
                let seen = Seen { at: now, idle_timeout_secs: r.idle_timeout_secs, app: a };
                s.entry(seen.app.name.clone()).or_default().insert(node.to_string(), seen);
            }
        }
        {
            let w = self.watchers.lock().unwrap();
            for (app, reqs) in r.requests {
                if let Some(tx) = w.get(&app) {
                    for req in reqs {
                        let _ = tx.send(req);
                    }
                }
            }
        }
        for m in r.minutes {
            self.store_minute(node, m).await?;
        }
        if r.logs_dropped > 0 {
            tracing::warn!("node {node} dropped {} request log entries", r.logs_dropped);
        }
        self.store_logs(node, r.logs).await?;
        output::store(&self.db, node, r.output).await?;
        self.counts.save(&self.db, now, r.last).await?;
        self.prune(now).await?;
        Ok(self.watched())
    }

    /// A removed node: what it said no longer counts.
    pub fn forget(&self, node: &str) {
        self.nodes.lock().unwrap().remove(node);
        self.platforms.lock().unwrap().remove(node);
        self.seen.write().unwrap().values_mut().for_each(|nodes| drop(nodes.remove(node)));
    }

    /// A node's last report, if it sent one since this service started.
    pub fn node(&self, name: &str) -> Option<crate::nodes::model::NodeLive> {
        let mut n = self.nodes.lock().unwrap().get(name).cloned()?;
        n.online = Utc::now() - n.reported_at < chrono::Duration::seconds(15);
        Some(n)
    }

    /// The most kv writes this month any node reported for `app` (each
    /// counts the cells it knows; an app's cells are normally all on one).
    pub fn kv_writes(&self, app: &str) -> Option<u64> {
        self.seen.read().unwrap().get(app).and_then(|nodes| nodes.values().map(|s| s.app.kv_writes).max())
    }

    /// The most queue messages this month any node reported for `app`, the
    /// same way.
    pub fn queue_sent(&self, app: &str) -> Option<u64> {
        self.seen.read().unwrap().get(app).and_then(|nodes| nodes.values().map(|s| s.app.queue_sent).max())
    }

    /// What these apps store and wrote this month, by the node that says the
    /// most, of those that reported lately: an app's cells are normally all
    /// on one.
    pub fn usage(&self, apps: Vec<String>) -> Vec<crate::quotas::Said> {
        let seen = self.seen.read().unwrap();
        let since = Utc::now() - chrono::Duration::seconds(STALE_SECS);
        let said = apps.into_iter().filter_map(|app| {
            let nodes: Vec<&Seen> = seen.get(&app)?.values().filter(|s| s.at > since).collect();
            Some(crate::quotas::Said {
                stored_bytes: nodes.iter().map(|s| s.app.stored_bytes).max()?,
                kv_writes: nodes.iter().map(|s| s.app.kv_writes).max()?,
                app,
            })
        });
        said.collect()
    }

    /// Open WebSockets of `app` over all nodes: those the app serves itself,
    /// and its objects' per binding (each socket is on one node).
    pub fn sockets(&self, app: &str) -> (u64, std::collections::BTreeMap<String, u64>) {
        let seen = self.seen.read().unwrap();
        let mut own = 0;
        let mut objects = std::collections::BTreeMap::new();
        for s in seen.get(app).map(|n| n.values().collect::<Vec<_>>()).unwrap_or_default() {
            own += s.app.ws_open;
            for (b, n) in &s.app.object_sockets {
                *objects.entry(b.clone()).or_insert(0) += n;
            }
        }
        (own, objects)
    }

    /// The kv write limit nodes use: None if no node reported one yet,
    /// Some(None) for no limit.
    pub fn kv_write_limit(&self) -> Option<Option<u64>> {
        *self.kv_limit.lock().unwrap()
    }

    /// The limit on messages an app sends in a month, the same way.
    pub fn queue_limit(&self) -> Option<Option<u64>> {
        *self.queue_limit.lock().unwrap()
    }

    /// The platforms and Dart versions of the nodes that reported lately.
    pub fn platform(&self) -> Platform {
        let since = Utc::now() - chrono::Duration::seconds(PLATFORM_SECS);
        let mut by: HashMap<(String, String), Vec<String>> = HashMap::new();
        for (node, (at, target, dart)) in self.platforms.lock().unwrap().iter() {
            if *at >= since {
                by.entry((target.clone(), dart.clone())).or_default().push(node.clone());
            }
        }
        let mut builds: Vec<PlatformBuild> = by
            .into_iter()
            .map(|((target, dart), mut nodes)| {
                nodes.sort();
                PlatformBuild { target, dart, nodes }
            })
            .collect();
        builds.sort();
        Platform { builds, deploy_checks: true }
    }

    fn watched(&self) -> Vec<String> {
        let mut v: Vec<String> = self.watchers.lock().unwrap().keys().cloned().collect();
        v.sort();
        v
    }

    async fn store_minute(&self, node: &str, m: MinuteReport) -> ApiResult<()> {
        let row = app_minute::ActiveModel {
            report_id: Set(m.id),
            app: Set(m.app),
            node: Set(node.to_string()),
            minute: Set(m.minute),
            requests: Set(m.requests),
            s2xx: Set(m.s2xx),
            s3xx: Set(m.s3xx),
            s4xx: Set(m.s4xx),
            s5xx: Set(m.s5xx),
            cold_starts: Set(m.cold_starts),
            cpu_micros: Set(m.cpu_micros),
            cpu_samples: Set(m.cpu_samples),
            latency: Set(serde_json::to_string(&m.latency).unwrap_or_default()),
            paths: Set(serde_json::to_string(&m.paths).unwrap_or_default()),
            other_paths: Set(m.other_paths),
            samples: Set(m.samples),
            cpu_centi_sum: Set(m.cpu_centi_sum),
            cpu_centi_max: Set(m.cpu_centi_max),
            mem_sum: Set(m.mem_sum),
            mem_max: Set(m.mem_max),
            ..Default::default()
        };
        app_minute::Entity::insert(row).on_conflict(once()).exec_without_returning(&self.db).await?;
        Ok(())
    }

    /// Keeps a report's requests, in one insert.
    async fn store_logs(&self, node: &str, logs: Vec<RequestDto>) -> ApiResult<()> {
        if logs.is_empty() {
            return Ok(());
        }
        let rows = logs.into_iter().map(|r| request_log::ActiveModel {
            request_id: Set(r.id),
            app: Set(r.app),
            node: Set(node.to_string()),
            at: Set(r.at as i64),
            method: Set(r.method),
            path: Set(r.path),
            status: Set(i32::from(r.status)),
            micros: Set(r.micros as i64),
            cpu_micros: Set(r.cpu_micros.map(|v| v as i64)),
            mem_bytes: Set(r.mem_bytes.map(|v| v as i64)),
            note: Set(r.note),
            client_ip: Set(r.client_ip),
            http_version: Set(r.http_version),
            host: Set(r.host),
            user_agent: Set(r.user_agent),
            referer: Set(r.referer),
            country: Set(r.country),
            request_bytes: Set(r.request_bytes.map(|v| v as i64)),
            response_bytes: Set(r.response_bytes as i64),
            content_type: Set(r.content_type),
            ..Default::default()
        });
        // SQLite allows ~32k bound values per statement: 21 columns, so
        // batches of 1000 stay well under it.
        let rows: Vec<request_log::ActiveModel> = rows.collect();
        for chunk in rows.chunks(1000) {
            request_log::Entity::insert_many(chunk.to_vec()).on_conflict(once()).exec_without_returning(&self.db).await?;
        }
        Ok(())
    }

    /// `name`'s request log, newest first, if you may see the app.
    pub async fn logs(&self, me: &AuthUser, name: &str, q: LogQuery) -> ApiResult<LogPage> {
        let app = self.apps.access(me, name).await?.0;
        let name = app.name.as_str();
        let limit = q.limit.clamp(1, 200);
        let mut find = request_log::Entity::find().filter(request_log::Column::App.eq(name));
        if let Some(before) = q.before {
            find = find.filter(request_log::Column::Id.lt(before));
        }
        if let Some(status) = q.status.as_deref() {
            let range = |lo: i32, hi: i32| Condition::all().add(request_log::Column::Status.gte(lo)).add(request_log::Column::Status.lt(hi));
            find = find.filter(match status {
                "2xx" => range(200, 300),
                "3xx" => range(300, 400),
                "4xx" => range(400, 500),
                "5xx" => range(500, 600),
                "errors" => Condition::all().add(request_log::Column::Status.gte(400)),
                other => return Err(ApiError::BadRequest(format!("status {other:?}: use 2xx, 3xx, 4xx, 5xx or errors"))),
            });
        }
        if let Some(m) = q.method.as_deref().filter(|m| !m.is_empty()) {
            find = find.filter(request_log::Column::Method.eq(m.to_uppercase()));
        }
        if let Some(from) = q.from {
            find = find.filter(request_log::Column::At.gte(from));
        }
        if let Some(to) = q.to {
            find = find.filter(request_log::Column::At.lte(to));
        }
        if let Some(text) = q.search.as_deref().filter(|t| !t.is_empty()) {
            find = find.filter(request_log::Column::Path.contains(text));
        }
        let rows = find.order_by_desc(request_log::Column::Id).limit(limit + 1).all(&self.db).await?;
        let more = rows.len() as u64 > limit;
        let logs: Vec<LoggedRequest> = rows.into_iter().take(limit as usize).map(logged).collect();
        let next = if more { logs.last().map(|l| l.log_id) } else { None };
        Ok(LogPage { logs, next })
    }

    /// What `name` printed, and what its nodes said about it, if you may see
    /// the app.
    pub async fn output(&self, me: &AuthUser, name: &str, q: OutputQuery) -> ApiResult<OutputPage> {
        let app = self.apps.access(me, name).await?.0;
        output::page(&self.db, &app.name, q).await
    }

    /// Drops summaries and logs that are too old, and what gone nodes and
    /// apps left in memory, at most once an hour.
    async fn prune(&self, now: DateTime<Utc>) -> ApiResult<()> {
        {
            let mut p = self.pruned.lock().unwrap();
            if p.is_some_and(|t| (now - t).num_seconds() < 3600) {
                return Ok(());
            }
            *p = Some(now);
        }
        self.platforms.lock().unwrap().retain(|_, (at, ..)| (now - *at).num_seconds() < PLATFORM_SECS);
        self.seen.write().unwrap().retain(|_, nodes| {
            nodes.retain(|_, s| (now - s.at).num_seconds() < KEEP_SEEN_SECS);
            !nodes.is_empty()
        });
        app_minute::Entity::delete_many()
            .filter(app_minute::Column::Minute.lt(now.timestamp() - KEEP_MINUTES_SECS))
            .exec(&self.db)
            .await?;
        request_log::Entity::delete_many()
            .filter(request_log::Column::At.lt((now.timestamp() - self.keep_logs_secs) * 1000))
            .exec(&self.db)
            .await?;
        output::prune(&self.db, (now.timestamp() - self.keep_logs_secs) * 1000).await?;
        Ok(())
    }

    /// Starts watching `name`'s live logs, if you may see the app. Nodes
    /// start sending its requests with their next report.
    pub async fn watch(&self, me: &AuthUser, name: &str) -> ApiResult<Watching> {
        let app = self.apps.access(me, name).await?.0;
        let name = app.name.as_str();
        let rx = self
            .watchers
            .lock()
            .unwrap()
            .entry(name.to_string())
            .or_insert_with(|| broadcast::channel(1024).0)
            .subscribe();
        Ok(Watching { rx, app: name.to_string(), watchers: self.watchers.clone() })
    }

    /// `name`'s state, if you may see the app.
    pub async fn app(&self, me: &AuthUser, name: &str) -> ApiResult<AppLive> {
        let app = self.apps.access(me, name).await?.0;
        let name = app.name.as_str();
        self.load().await?;
        Ok(self.summary(name))
    }

    /// `name`'s requests over `range` (`1h`, `24h` or `7d`), if you may see
    /// the app.
    pub async fn stats(&self, me: &AuthUser, name: &str, range: &str) -> ApiResult<AppStats> {
        let app = self.apps.access(me, name).await?.0;
        let name = app.name.as_str();
        let (span, step) = match range {
            "1h" => (3600, 60),
            "24h" => (86_400, 900),
            "7d" => (7 * 86_400, 3600),
            _ => return Err(ApiError::BadRequest(format!("range {range:?}: use 1h, 24h or 7d"))),
        };
        let now = Utc::now().timestamp();
        let end = now / step * step + step; // the current step, still filling
        let start = end - span;
        let rows = app_minute::Entity::find()
            .filter(app_minute::Column::App.eq(name))
            .filter(app_minute::Column::Minute.gte(start))
            .order_by_asc(app_minute::Column::Minute)
            .all(&self.db)
            .await?;
        Ok(summarize(range, start, end, step, &rows))
    }

    /// The app over the nodes that reported it lately.
    pub fn summary(&self, name: &str) -> AppLive {
        let now = Utc::now();
        let s = self.seen.read().unwrap();
        let fresh: Vec<(&String, &Seen)> = s
            .get(name)
            .map(|m| m.iter().filter(|(_, seen)| (now - seen.at).num_seconds() <= STALE_SECS).collect())
            .unwrap_or_default();
        let has = |state: &str| fresh.iter().any(|(_, seen)| seen.app.state == state);
        let state = if fresh.is_empty() {
            "unknown"
        } else if has("serving") {
            "serving"
        } else if has("idle") {
            "idle"
        } else {
            "stopped"
        };
        let running: Vec<&AppReport> = fresh.iter().map(|(_, seen)| &seen.app).filter(|a| a.state != "stopped").collect();
        let sum_f = |f: fn(&AppReport) -> Option<f32>| running.iter().filter_map(|a| f(a)).reduce(|x, y| x + y);
        let sum_u = |f: fn(&AppReport) -> Option<u64>| running.iter().filter_map(|a| f(a)).reduce(|x, y| x + y);
        let stops_in_secs = (state == "idle")
            .then(|| {
                fresh
                    .iter()
                    .filter(|(_, seen)| seen.app.state == "idle")
                    .map(|(_, seen)| seen.app.idle_timeout_secs.unwrap_or(seen.idle_timeout_secs).saturating_sub(seen.app.idle_secs))
                    .max()
            })
            .flatten();
        let counted = self.counts.of(name);
        // A node that had no request since it started doesn't know the last.
        let idle = fresh.iter().filter(|(_, seen)| seen.app.requests > 0).map(|(_, seen)| seen.app.idle_secs).min();
        let before = counted.last_request_at.map(|at| ((now.timestamp_millis() - at) / 1000).max(0) as u64);
        AppLive {
            state: state.into(),
            cpu_percent: sum_f(|a| a.cpu_percent),
            mem_bytes: sum_u(|a| a.mem_bytes),
            mem_limit_bytes: running.iter().filter_map(|a| a.mem_limit_bytes).max(),
            in_flight: fresh.iter().map(|(_, seen)| seen.app.in_flight).sum(),
            copies: running.iter().map(|a| a.copies.max(1)).sum(),
            idle_secs: if fresh.is_empty() { None } else { idle.into_iter().chain(before).min() },
            stops_in_secs,
            uptime_secs: running.iter().filter_map(|a| a.uptime_secs).max(),
            requests: counted.requests,
            starts: counted.starts,
            crashes: counted.crashes,
            crashing: fresh.iter().filter_map(|(_, seen)| seen.app.crashing.clone()).max_by_key(|c| c.in_a_row),
            early_stops: counted.early_stops,
            reported_at: fresh.iter().map(|(_, seen)| seen.at).max(),
            nodes: fresh
                .iter()
                .map(|(n, seen)| NodeApp { node: (*n).clone(), reported_at: seen.at, app: seen.app.clone() })
                .collect(),
        }
    }
}

/// Leaves out what's stored already: a node whose report timed out sends the
/// same rows again.
pub(super) fn once() -> OnConflict {
    OnConflict::new().do_nothing().to_owned()
}

/// Filters for [`LiveService::logs`].
pub struct LogQuery {
    /// Only entries older than this `log_id` (the next page).
    pub before: Option<i64>,
    pub limit: u64,
    /// `2xx`, `3xx`, `4xx`, `5xx` or `errors` (4xx and 5xx).
    pub status: Option<String>,
    pub method: Option<String>,
    /// Text the path (with its query) contains.
    pub search: Option<String>,
    /// Unix time in milliseconds: not before, and not after.
    pub from: Option<i64>,
    pub to: Option<i64>,
}

fn logged(r: request_log::Model) -> LoggedRequest {
    LoggedRequest {
        log_id: r.id,
        node: r.node,
        request: RequestDto {
            id: r.request_id,
            app: r.app,
            at: r.at as u64,
            method: r.method,
            path: r.path,
            status: r.status as u16,
            micros: r.micros as u64,
            cpu_micros: r.cpu_micros.map(|v| v as u64),
            mem_bytes: r.mem_bytes.map(|v| v as u64),
            note: r.note,
            client_ip: r.client_ip,
            http_version: r.http_version,
            host: r.host,
            user_agent: r.user_agent,
            referer: r.referer,
            country: r.country,
            request_bytes: r.request_bytes.map(|v| v as u64),
            response_bytes: r.response_bytes as u64,
            content_type: r.content_type,
            request_headers: Vec::new(),
            response_headers: Vec::new(),
        },
    }
}

/// The bucket's upper bound in ms where `q` (0..1) of the requests fall.
fn percentile(hist: &[i64], q: f64) -> Option<f64> {
    let total: i64 = hist.iter().sum();
    if total == 0 {
        return None;
    }
    let want = (total as f64 * q).ceil() as i64;
    let mut seen = 0;
    for (i, n) in hist.iter().enumerate() {
        seen += n;
        if seen >= want {
            return Some(LATENCY_BUCKETS_MS.get(i).copied().unwrap_or(LATENCY_BUCKETS_MS[LATENCY_BUCKETS_MS.len() - 1] * 2.0));
        }
    }
    None
}

fn add(into: &mut Vec<i64>, from: &[i64]) {
    if into.len() < from.len() {
        into.resize(from.len(), 0);
    }
    for (a, b) in into.iter_mut().zip(from) {
        *a += b;
    }
}

/// One node's samples of a minute, added up.
#[derive(Default)]
struct Samples {
    n: i64,
    cpu: i64,
    mem: i64,
    cpu_peak: i64,
    mem_peak: i64,
}

/// CPU and memory of one minute, all nodes together.
#[derive(Default, Clone, Copy)]
struct Usage {
    /// Hundredths of a percent, bytes: averages summed over nodes.
    cpu: f64,
    mem: f64,
    cpu_peak: i64,
    mem_peak: i64,
}

fn summarize(range: &str, start: i64, end: i64, step: i64, rows: &[app_minute::Model]) -> AppStats {
    let n = ((end - start) / step) as usize;
    let mut series: Vec<(StatsPoint, Vec<i64>)> = (0..n)
        .map(|i| {
            let p = StatsPoint {
                at: start + i as i64 * step,
                requests: 0,
                s2xx: 0,
                s3xx: 0,
                s4xx: 0,
                s5xx: 0,
                p95_ms: None,
                cpu_percent: None,
                cpu_peak_percent: None,
                mem_bytes: None,
                mem_peak_bytes: None,
            };
            (p, Vec::new())
        })
        .collect();
    let mut totals = StatsTotals::default();
    let mut hist = Vec::new();
    let (mut cpu, mut cpu_n) = (0i64, 0i64);
    let mut paths: HashMap<String, i64> = HashMap::new();
    let mut nodes = HashSet::new();
    // Per minute, the nodes' usage added up (each node runs its own process).
    let mut usage: std::collections::BTreeMap<i64, Usage> = std::collections::BTreeMap::new();
    // A node that restarted within a minute sent it in two parts.
    let mut samples: HashMap<(i64, &str), Samples> = HashMap::new();
    for r in rows {
        nodes.insert(&r.node);
        if r.samples > 0 {
            let s = samples.entry((r.minute, &r.node)).or_default();
            s.n += r.samples;
            s.cpu += r.cpu_centi_sum;
            s.mem += r.mem_sum;
            s.cpu_peak = s.cpu_peak.max(r.cpu_centi_max);
            s.mem_peak = s.mem_peak.max(r.mem_max);
        }
        let lat: Vec<i64> = serde_json::from_str(&r.latency).unwrap_or_default();
        let ps: HashMap<String, i64> = serde_json::from_str(&r.paths).unwrap_or_default();
        if let Some((p, h)) = series.get_mut(((r.minute - start) / step) as usize) {
            p.requests += r.requests;
            p.s2xx += r.s2xx;
            p.s3xx += r.s3xx;
            p.s4xx += r.s4xx;
            p.s5xx += r.s5xx;
            add(h, &lat);
        }
        totals.requests += r.requests;
        totals.s2xx += r.s2xx;
        totals.s3xx += r.s3xx;
        totals.s4xx += r.s4xx;
        totals.s5xx += r.s5xx;
        totals.cold_starts += r.cold_starts;
        cpu += r.cpu_micros;
        cpu_n += r.cpu_samples;
        add(&mut hist, &lat);
        for (path, c) in ps {
            *paths.entry(path).or_default() += c;
        }
    }
    for ((minute, _), s) in samples {
        let u = usage.entry(minute).or_default();
        u.cpu += s.cpu as f64 / s.n as f64;
        u.mem += s.mem as f64 / s.n as f64;
        u.cpu_peak += s.cpu_peak;
        u.mem_peak += s.mem_peak;
    }
    // Each point: the average of the minutes the app ran, and the peak.
    let mut per_point: HashMap<usize, Vec<Usage>> = HashMap::new();
    for (minute, u) in &usage {
        per_point.entry(((minute - start) / step) as usize).or_default().push(*u);
    }
    let avg = |us: &[Usage], f: fn(&Usage) -> f64| us.iter().map(f).sum::<f64>() / us.len() as f64;
    for (i, us) in &per_point {
        if let Some((p, _)) = series.get_mut(*i) {
            p.cpu_percent = Some(avg(us, |u| u.cpu) / 100.0);
            p.cpu_peak_percent = us.iter().map(|u| u.cpu_peak).max().map(|c| c as f64 / 100.0);
            p.mem_bytes = Some(avg(us, |u| u.mem) as i64);
            p.mem_peak_bytes = us.iter().map(|u| u.mem_peak).max();
        }
    }
    let all: Vec<Usage> = usage.values().copied().collect();
    if !all.is_empty() {
        totals.cpu_percent = Some(avg(&all, |u| u.cpu) / 100.0);
        totals.cpu_peak_percent = all.iter().map(|u| u.cpu_peak).max().map(|c| c as f64 / 100.0);
        totals.mem_bytes = Some(avg(&all, |u| u.mem) as i64);
        totals.mem_peak_bytes = all.iter().map(|u| u.mem_peak).max();
    }
    totals.p50_ms = percentile(&hist, 0.50);
    totals.p95_ms = percentile(&hist, 0.95);
    totals.p99_ms = percentile(&hist, 0.99);
    totals.cpu_ms = (cpu_n > 0).then_some(cpu as f64 / cpu_n as f64 / 1000.0);
    let mut paths: Vec<PathCount> = paths.into_iter().map(|(path, requests)| PathCount { path, requests }).collect();
    paths.sort_by(|a, b| b.requests.cmp(&a.requests).then(a.path.cmp(&b.path)));
    paths.truncate(20);
    AppStats {
        range: range.into(),
        step,
        totals,
        series: series
            .into_iter()
            .map(|(mut p, h)| {
                p.p95_ms = percentile(&h, 0.95);
                p
            })
            .collect(),
        paths,
    }
}

#[cfg(test)]
mod tests {
    use super::percentile;

    #[test]
    fn percentiles_from_buckets() {
        // 90 requests ≤1 ms, 9 ≤50 ms, 1 slower than 10 s
        let mut h = vec![0; 14];
        (h[0], h[5], h[13]) = (90, 9, 1);
        assert_eq!(percentile(&h, 0.5), Some(1.0));
        assert_eq!(percentile(&h, 0.95), Some(50.0));
        assert_eq!(percentile(&h, 1.0), Some(20_000.0));
        assert_eq!(percentile(&[0; 14], 0.5), None);
    }
}
