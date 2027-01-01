use std::collections::HashMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// `POST /v1/node/report`: what a node sees now.
#[derive(Deserialize, ToSchema)]
pub struct NodeReport {
    /// Cores on the node (CPU % is per core: 200% = two cores).
    pub cores: u32,
    /// The platform builds must be made for, like `linux-x64`; empty from
    /// nodes older than this field.
    #[serde(default)]
    pub target: String,
    /// The Dart version the node runs apps with; builds must use it.
    #[serde(default)]
    pub dart: String,
    pub idle_timeout_secs: u64,
    pub apps: Vec<AppReport>,
    /// Live-log requests of the apps someone watches, oldest first.
    #[serde(default)]
    pub requests: HashMap<String, Vec<RequestDto>>,
    /// Per-minute summaries that finished since the last report.
    #[serde(default)]
    pub minutes: Vec<MinuteReport>,
    /// The request log: every request since the last report, no headers.
    #[serde(default)]
    pub logs: Vec<RequestDto>,
    /// Requests the node left out (more than it keeps between reports).
    #[serde(default)]
    pub logs_dropped: u64,
    /// What apps printed since the last report, and their starts, stops and
    /// crashes, oldest first.
    #[serde(default)]
    pub output: Vec<OutputDto>,
    /// The node's kv settings; absent from nodes older than kv.
    #[serde(default)]
    pub kv: Option<NodeKv>,
    /// The node's queue settings; absent from nodes older than queues.
    #[serde(default)]
    pub queues: Option<NodeQueues>,
    /// The node's release (`v0.4.0`); empty from older nodes.
    #[serde(default)]
    pub version: String,
    /// Whether it's paused now.
    #[serde(default)]
    pub paused: bool,
    /// It calls this service over plain HTTP from another machine.
    #[serde(default)]
    pub plain_http: bool,
    /// It serves apps on more than its loopback address.
    #[serde(default)]
    pub open_port: bool,
    /// It can update itself (installed with the update unit).
    #[serde(default)]
    pub can_update: bool,
    /// How its last update went, like `failed v0.4.0: ...`.
    #[serde(default)]
    pub update_status: Option<String>,
    /// Another one each time the node starts, which is when its counts begin
    /// at 0; empty from older nodes.
    #[serde(default)]
    pub run: String,
    /// The node is stopping: this is its last report.
    #[serde(default)]
    pub last: bool,
    /// How the other nodes reach it, and whether it reaches them; absent from
    /// older nodes, and while apps are in a folder.
    #[serde(default)]
    pub link: Option<crate::nodes::links::LinkReport>,
}

/// A node's kv settings.
#[derive(Deserialize, ToSchema)]
pub struct NodeKv {
    /// Writes allowed per app per month; none means no limit.
    pub write_limit: Option<u64>,
}

/// A node's queue settings.
#[derive(Deserialize, ToSchema)]
pub struct NodeQueues {
    /// Messages allowed per app per month; none means no limit.
    pub limit: Option<u64>,
}

/// Upper bounds of the latency buckets nodes count in, in milliseconds; one
/// more bucket holds everything slower.
pub const LATENCY_BUCKETS_MS: [f64; 13] =
    [1.0, 2.0, 5.0, 10.0, 25.0, 50.0, 100.0, 250.0, 500.0, 1000.0, 2500.0, 5000.0, 10000.0];

/// One app's requests in one minute, from a node.
#[derive(Deserialize, ToSchema)]
pub struct MinuteReport {
    /// Unique per app and minute. A node sends it again if it missed the
    /// answer; empty from older nodes.
    #[serde(default)]
    pub id: String,
    pub app: String,
    /// Unix time of the minute's start, in seconds.
    pub minute: i64,
    pub requests: i64,
    pub s2xx: i64,
    pub s3xx: i64,
    pub s4xx: i64,
    pub s5xx: i64,
    pub cold_starts: i64,
    pub cpu_micros: i64,
    pub cpu_samples: i64,
    /// Requests per latency bucket (`LATENCY_BUCKETS_MS`, plus one slower).
    pub latency: Vec<i64>,
    /// Requests per path, the busiest 50.
    #[serde(default)]
    pub paths: HashMap<String, i64>,
    #[serde(default)]
    pub other_paths: i64,
    /// The process sampled while it ran: how many times, the sums and peaks
    /// of CPU (hundredths of a percent of one core) and memory (bytes).
    #[serde(default)]
    pub samples: i64,
    #[serde(default)]
    pub cpu_centi_sum: i64,
    #[serde(default)]
    pub cpu_centi_max: i64,
    #[serde(default)]
    pub mem_sum: i64,
    #[serde(default)]
    pub mem_max: i64,
}

/// `GET /v1/platform`: what builds must be made for, from what the nodes
/// reported. `dod deploy` builds for this, wherever it runs.
#[derive(Serialize, ToSchema)]
pub struct Platform {
    /// One entry per platform and Dart version in use; empty until a node
    /// has reported (they do every few seconds).
    pub builds: Vec<PlatformBuild>,
    /// A deploy can ask for a check first (`check`): a service without this
    /// would leave it out and deploy.
    pub deploy_checks: bool,
}

#[derive(Serialize, ToSchema, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct PlatformBuild {
    /// `linux-x64`, `linux-arm64`, `macos-arm64`, ...
    pub target: String,
    /// The Dart version, like `3.14.1`; empty if the node didn't say.
    pub dart: String,
    /// The nodes that run it.
    pub nodes: Vec<String>,
}

/// The answer to a node's report.
#[derive(Serialize, ToSchema)]
pub struct ReportAnswer {
    /// Apps whose live logs someone is watching: send their requests.
    pub watch: Vec<String>,
    /// An admin paused this node: stop every app and serve none.
    pub paused: bool,
    /// Apps whose team has no room left: they can't store more.
    pub full: Vec<String>,
    /// Apps whose team used its KV writes for the month.
    pub no_writes: Vec<String>,
    /// Where apps are reached now (`https://{app}.example.com`), for their
    /// `APP_URL`: changes when an admin sets the apps' domain.
    pub apps_url: Option<String>,
    /// This service's address, once it has HTTPS: a node that joined over
    /// plain HTTP moves to it.
    pub api_url: Option<String>,
    /// Which env key opens the sealed secrets now: a node with another one
    /// asks for it (`GET /v1/node/env-key`).
    pub env_key: String,
    /// Update to this release (an admin started it in the console).
    pub update_to: Option<String>,
    /// That request's id: a new one for each start, so a failed update is
    /// tried again when an admin starts it again.
    pub update_id: Option<String>,
}

/// An app's requests over a time range, for charts.
#[derive(Serialize, ToSchema)]
pub struct AppStats {
    /// `1h`, `24h` or `7d`.
    pub range: String,
    /// Seconds per point.
    pub step: i64,
    pub totals: StatsTotals,
    /// Oldest first, one per `step`, including empty ones.
    pub series: Vec<StatsPoint>,
    /// The busiest paths over the range.
    pub paths: Vec<PathCount>,
}

#[derive(Serialize, ToSchema, Default)]
pub struct StatsTotals {
    pub requests: i64,
    pub s2xx: i64,
    pub s3xx: i64,
    pub s4xx: i64,
    pub s5xx: i64,
    pub cold_starts: i64,
    /// Upper bounds of the percentile's latency bucket, in ms; none without
    /// requests.
    pub p50_ms: Option<f64>,
    pub p95_ms: Option<f64>,
    pub p99_ms: Option<f64>,
    /// Mean CPU time of requests measured alone, in ms.
    pub cpu_ms: Option<f64>,
    /// CPU of the app's processes while they ran, percent of one core: the
    /// average and the highest sample. None if it never ran.
    pub cpu_percent: Option<f64>,
    pub cpu_peak_percent: Option<f64>,
    /// Memory of the app's processes while they ran, bytes.
    pub mem_bytes: Option<i64>,
    pub mem_peak_bytes: Option<i64>,
}

#[derive(Serialize, ToSchema)]
pub struct StatsPoint {
    /// Unix time of the point's start, in seconds.
    pub at: i64,
    pub requests: i64,
    pub s2xx: i64,
    pub s3xx: i64,
    pub s4xx: i64,
    pub s5xx: i64,
    pub p95_ms: Option<f64>,
    /// CPU in percent of one core, all nodes together, averaged over the
    /// minutes the app ran in this point; and the highest sample. None
    /// while it slept.
    pub cpu_percent: Option<f64>,
    pub cpu_peak_percent: Option<f64>,
    /// Memory in bytes, all nodes together, the same way.
    pub mem_bytes: Option<i64>,
    pub mem_peak_bytes: Option<i64>,
}

#[derive(Serialize, ToSchema)]
pub struct PathCount {
    pub path: String,
    pub requests: i64,
}

/// One app on one node.
#[derive(Deserialize, Serialize, ToSchema, Clone)]
pub struct AppReport {
    pub name: String,
    /// `serving` (requests in flight), `idle` (running, waiting) or `stopped`.
    pub state: String,
    pub version: Option<String>,
    pub pid: Option<u32>,
    pub uptime_secs: Option<u64>,
    /// Per core: 100 = one full core.
    pub cpu_percent: Option<f32>,
    pub mem_bytes: Option<u64>,
    pub mem_limit_bytes: Option<u64>,
    pub in_flight: u64,
    /// Copies running: more than one while one isn't enough. CPU and memory
    /// are of all of them together.
    #[serde(default)]
    pub copies: u64,
    /// Since its last request ended.
    pub idle_secs: u64,
    /// Its own idle timeout, when running (else the node's applies).
    #[serde(default)]
    pub idle_timeout_secs: Option<u64>,
    /// Counted since the node started.
    pub requests: u64,
    pub starts: u64,
    pub crashes: u64,
    /// Set while it keeps crashing; none from older nodes.
    #[serde(default)]
    pub crashing: Option<Crashing>,
    /// Stopped before the idle timeout to free memory for other apps.
    #[serde(default)]
    pub early_stops: u64,
    /// kv and durable object writes this month in the cells the node knows.
    #[serde(default)]
    pub kv_writes: u64,
    /// Messages it sent this month to the queues the node has.
    #[serde(default)]
    pub queue_sent: u64,
    /// Bytes its KV stores, durable objects and queues take, in the cells
    /// the node knows.
    #[serde(default)]
    pub stored_bytes: u64,
    /// WebSockets the app serves itself, open now on the node.
    #[serde(default)]
    pub ws_open: u64,
    /// Requests answered 503 because every copy was at `max_in_flight`,
    /// since the node started.
    #[serde(default)]
    pub shed: u64,
    /// Its durable objects' WebSockets the node holds, per binding.
    #[serde(default)]
    pub object_sockets: std::collections::BTreeMap<String, u64>,
}

/// An app that crashed, or didn't start, more than twice in a row. It starts
/// again later each time.
#[derive(Deserialize, Serialize, ToSchema, Clone, Debug, PartialEq)]
pub struct Crashing {
    pub in_a_row: u32,
    /// The last one's reason.
    pub why: String,
    /// Until it may start again; 0: it runs, or the next request starts it.
    pub wait_secs: u64,
}

/// One finished request: Cloudflare-style request fields. Headers come only
/// in live logs, and are never stored.
#[derive(Deserialize, Serialize, ToSchema, Clone)]
pub struct RequestDto {
    /// Unique per request.
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub app: String,
    /// Unix time in milliseconds.
    pub at: u64,
    pub method: String,
    pub path: String,
    pub status: u16,
    /// Wall time, in microseconds.
    pub micros: u64,
    /// CPU time, when the request ran alone in its process.
    pub cpu_micros: Option<u64>,
    /// Memory after it, when it ran alone.
    pub mem_bytes: Option<u64>,
    /// `cold start`, `no response within 30s`, ...
    #[serde(default)]
    pub note: String,
    /// The client's address: the connection's, or what a proxy the node
    /// trusts said in `X-Forwarded-For`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_ip: Option<String>,
    /// `HTTP/1.1`, ...
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http_version: Option<String>,
    #[serde(default)]
    pub host: Option<String>,
    #[serde(default)]
    pub user_agent: Option<String>,
    #[serde(default)]
    pub referer: Option<String>,
    /// Two letters, when Cloudflare is in front (`cf-ipcountry`).
    #[serde(default)]
    pub country: Option<String>,
    /// From the request's `content-length`.
    #[serde(default)]
    pub request_bytes: Option<u64>,
    /// Response body bytes sent.
    #[serde(default)]
    pub response_bytes: u64,
    #[serde(default)]
    pub content_type: Option<String>,
    /// `[name, value]` pairs as sent; credentials and cookies are masked on
    /// the node and never leave it.
    #[serde(default)]
    pub request_headers: Vec<[String; 2]>,
    #[serde(default)]
    pub response_headers: Vec<[String; 2]>,
}

/// An app's state on the nodes, for the console.
#[derive(Serialize, ToSchema, Clone)]
pub struct AppLive {
    /// `serving`, `idle`, `stopped`, or `unknown` when no node reported it
    /// lately.
    pub state: String,
    /// CPU over all its processes; per core (100 = one core).
    pub cpu_percent: Option<f32>,
    pub mem_bytes: Option<u64>,
    pub mem_limit_bytes: Option<u64>,
    pub in_flight: u64,
    /// Processes running it over all nodes: more than one per node while one
    /// isn't enough.
    pub copies: u64,
    /// Seconds since its last request ended (the least over the nodes), also
    /// if they restarted since; none if it's not known to have had one.
    pub idle_secs: Option<u64>,
    /// When it stops if nothing comes, in seconds; for idle apps.
    pub stops_in_secs: Option<u64>,
    pub uptime_secs: Option<u64>,
    /// Requests, starts, crashes and early stops are counted since the app
    /// was made, over all nodes and their restarts.
    pub requests: u64,
    pub starts: u64,
    pub crashes: u64,
    /// Set while it keeps crashing on a node: the one with the most.
    pub crashing: Option<Crashing>,
    /// Stopped before the idle timeout to free memory for other apps.
    pub early_stops: u64,
    /// The newest report.
    pub reported_at: Option<DateTime<Utc>>,
    /// Each node that reported it.
    pub nodes: Vec<NodeApp>,
}

/// The app on one node.
#[derive(Serialize, ToSchema, Clone)]
pub struct NodeApp {
    pub node: String,
    pub reported_at: DateTime<Utc>,
    #[serde(flatten)]
    pub app: AppReport,
}

/// One line an app printed, or its node said about it.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct OutputDto {
    /// The node's id for it.
    pub id: String,
    pub app: String,
    /// Unix time in milliseconds.
    pub at: u64,
    /// See `OutputLine`.
    pub kind: String,
    pub text: String,
}

/// One line of an app's output.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct OutputLine {
    /// Its place in the log, for `before` and `after`.
    pub seq: i64,
    pub node: String,
    /// Unix time in milliseconds.
    pub at: u64,
    /// `out` and `err`: the app printed it. From the node: `start`, `stop`,
    /// `crash`, `limit`, `warn`, and `skipped` for lines left out.
    pub kind: String,
    pub text: String,
}

/// Lines of an app's output, oldest first.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct OutputPage {
    pub lines: Vec<OutputLine>,
    /// There are more: older ones, or newer ones with `after`.
    pub more: bool,
}

/// A page of the request log, newest first.
#[derive(Serialize, ToSchema)]
pub struct LogPage {
    pub logs: Vec<LoggedRequest>,
    /// Pass as `before` for the next (older) page; none at the end.
    pub next: Option<i64>,
}

/// A stored request.
#[derive(Serialize, ToSchema)]
pub struct LoggedRequest {
    /// Its place in the log (for paging).
    pub log_id: i64,
    pub node: String,
    #[serde(flatten)]
    pub request: RequestDto,
}
