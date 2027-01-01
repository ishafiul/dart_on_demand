//! The deploy service's API (`crates/api`), used once you've run `dod login`.
//! Types here mirror its JSON; its OpenAPI document is at `<api>/docs`.

use std::path::Path;
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::json;
use ureq::Agent;

use crate::source::Source;

pub struct Client {
    api: String,
    auth: String,
    agent: Agent,
}

#[derive(Deserialize)]
struct ErrorBody {
    error: String,
}

/// An answer, or a part of one, as the service gave it (for `--json`) and as
/// what it is.
pub struct Raw<T> {
    pub json: serde_json::Value,
    pub is: T,
}

impl<'de, T: DeserializeOwned> Deserialize<'de> for Raw<T> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let json = serde_json::Value::deserialize(d)?;
        let is = T::deserialize(&json).map_err(serde::de::Error::custom)?;
        Ok(Raw { json, is })
    }
}

impl<T> std::ops::Deref for Raw<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.is
    }
}

#[derive(Deserialize)]
pub struct Team {
    pub name: String,
    pub role: String,
}

#[derive(Deserialize)]
pub struct Me {
    pub email: String,
    pub admin: bool,
    pub teams: Vec<Team>,
    #[serde(default)]
    pub scopes: Vec<String>,
}

#[derive(Deserialize)]
pub struct Token {
    pub id: i64,
    pub name: String,
    pub prefix: String,
    pub created_at: DateTime<Utc>,
    pub last_used_at: Option<DateTime<Utc>>,
    pub expires_at: Option<DateTime<Utc>>,
    pub current: bool,
    /// The token it was made with, and ends with.
    #[serde(default)]
    pub parent_id: Option<i64>,
    #[serde(default)]
    pub scopes: Vec<String>,
    /// The only team, and the only app, it reaches.
    #[serde(default)]
    pub team: Option<String>,
    #[serde(default)]
    pub app: Option<String>,
}

/// What `dod token create` asks for.
#[derive(clap::Args)]
pub struct NewToken {
    /// Stop working after this many days.
    #[arg(long, value_name = "DAYS")]
    pub expires: Option<u32>,
    /// What it may do, like "apps:read apps:deploy"; may be given more than
    /// once. Without it: all that the token you're signed in with may.
    #[arg(long, value_name = "SCOPES")]
    pub scope: Vec<String>,
    /// Only for this team's apps.
    #[arg(long, conflicts_with = "app")]
    pub team: Option<String>,
    /// Only for this app (its name or id).
    #[arg(long)]
    pub app: Option<String>,
}

#[derive(Deserialize)]
pub struct Invitation {
    pub team: String,
    pub role: String,
    pub owners: Vec<String>,
}

#[derive(Deserialize)]
pub struct CreatedToken {
    pub token: String,
    #[serde(flatten)]
    pub info: Token,
}

#[derive(Deserialize)]
pub struct Member {
    pub email: String,
    pub role: String,
    /// Added, but they haven't accepted yet.
    #[serde(default)]
    pub pending: bool,
}

#[derive(Deserialize)]
pub struct Settings {
    pub limits: Vec<String>,
    pub env: Vec<String>,
}

#[derive(Deserialize)]
pub struct Version {
    pub version: String,
    pub build: String,
    pub size: u64,
    pub deployed_at: DateTime<Utc>,
    pub live: bool,
    pub settings: Settings,
    /// Empty from an older service, and for a version from before this was
    /// kept, which a newer one answers with `null`.
    #[serde(default, deserialize_with = "null_is_empty")]
    pub source: Source,
}

fn null_is_empty<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Source, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_default())
}

#[derive(Deserialize)]
pub struct App {
    /// Its id, unique on the server: `shop-k3f9x2`, its address.
    pub name: String,
    /// What its team calls it: `shop`. Empty from an older service.
    #[serde(default)]
    pub label: String,
    pub team: String,
    pub live: Option<Version>,
    /// Set for a preview of another app.
    #[serde(default)]
    pub preview: Option<serde_json::Value>,
}

#[derive(Deserialize)]
pub struct Preview {
    /// `pr-12`.
    pub preview: String,
    /// Its id, like an app's.
    pub app: String,
    pub live: Option<Version>,
    pub url: Option<String>,
    pub shared_data: bool,
    pub expires_at: Option<DateTime<Utc>>,
}

/// What to deploy, all of it uploaded.
#[derive(Serialize)]
pub struct Deploy<'a> {
    /// Empty: a static site.
    pub build: &'a str,
    pub settings: &'a str,
    pub assets: Option<&'a str>,
    pub libs: Option<&'a str>,
    /// Have a node start it first.
    pub check: bool,
    #[serde(flatten)]
    pub source: &'a Source,
}

/// What a deploy made live; also what `--json` writes.
#[derive(Deserialize, Serialize)]
pub struct Deployed {
    /// The app's id: `shop-k3f9x2`.
    pub app: String,
    pub team: String,
    pub version: String,
    pub previous: Option<String>,
    pub created: bool,
    /// Where the app is reached, if the service knows.
    #[serde(default)]
    pub url: Option<String>,
    /// The rest is for a preview: its name, when it's deleted, and the app's
    /// variables it doesn't have.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing_env: Vec<String>,
}

#[derive(Deserialize)]
pub struct Restarted {
    /// It was running: its nodes start it again now.
    pub running: bool,
}

#[derive(Deserialize)]
pub struct RolledBack {
    pub version: String,
    pub previous: Option<String>,
}

#[derive(Deserialize)]
pub struct EnvVar {
    pub name: String,
    pub updated_at: DateTime<Utc>,
    pub updated_by: Option<String>,
}

#[derive(Deserialize)]
pub struct EnvChanged {
    pub not_set: Vec<String>,
    /// Not said for the variables of previews.
    #[serde(default)]
    pub restarting: bool,
}

#[derive(Deserialize)]
pub struct Node {
    pub name: String,
    pub created_at: DateTime<Utc>,
    pub last_seen_at: Option<DateTime<Utc>>,
    /// False from servers older than pausing.
    #[serde(default)]
    pub paused: bool,
}

/// What builds must be made for (`GET /v1/platform`).
#[derive(Deserialize)]
pub struct Platform {
    pub builds: Vec<PlatformBuild>,
    /// It can check a version before it deploys it.
    #[serde(default)]
    pub deploy_checks: bool,
}

#[derive(Deserialize)]
pub struct PlatformBuild {
    pub target: String,
    pub dart: String,
    pub nodes: Vec<String>,
}

#[derive(Deserialize)]
pub struct CreatedNode {
    pub name: String,
    pub token: String,
    /// The install command for a new machine; absent from older servers.
    #[serde(default)]
    pub join_command: Option<String>,
}

/// Which lines `dod logs` wants.
pub struct OutputFilter {
    pub search: Option<String>,
    pub errors: bool,
    /// Unix time in milliseconds.
    pub from: Option<u64>,
}

/// Which requests `dod logs --requests` wants.
pub struct RequestFilter {
    /// In the path.
    pub search: Option<String>,
    /// `5xx`, `errors`, ...
    pub status: Option<String>,
    /// Unix time in milliseconds.
    pub from: Option<u64>,
}

#[derive(Deserialize)]
pub struct RequestPage {
    /// Newest first.
    pub logs: Vec<Raw<LoggedRequest>>,
    /// Passed as `before`, for older ones.
    pub next: Option<i64>,
}

#[derive(Deserialize)]
pub struct LoggedRequest {
    pub log_id: i64,
    /// Unix time in milliseconds.
    pub at: u64,
    pub method: String,
    pub path: String,
    pub status: u16,
    pub micros: u64,
    #[serde(default)]
    pub note: String,
}

#[derive(Deserialize)]
pub struct OutputLine {
    pub seq: i64,
    /// Unix time in milliseconds.
    pub at: u64,
    pub kind: String,
    pub text: String,
}

#[derive(Deserialize)]
pub struct OutputPage {
    pub lines: Vec<Raw<OutputLine>>,
    pub more: bool,
}

#[derive(Deserialize)]
pub struct Event {
    pub at: DateTime<Utc>,
    pub action: String,
    pub detail: String,
    pub by: Option<String>,
}

/// `a@b.com` as a URL path segment.
fn seg(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// A page's query.
fn page(prefix: Option<&str>, cursor: Option<&str>, limit: u32) -> String {
    let mut q = format!("limit={limit}");
    for (name, v) in [("prefix", prefix), ("cursor", cursor)] {
        if let Some(v) = v {
            q.push_str(&format!("&{name}={}", seg(v)));
        }
    }
    q
}

/// One of an app's own domains.
#[derive(Deserialize)]
pub struct AppDomain {
    pub domain: String,
    pub checked: bool,
    pub main: bool,
    pub url: String,
    pub records: Vec<DnsRecord>,
}

#[derive(Deserialize)]
pub struct DnsRecord {
    pub kind: String,
    pub name: String,
    pub value: String,
}

/// An app's key-value stores.
#[derive(Deserialize)]
pub struct KvStores {
    pub stores: Vec<KvStore>,
}

#[derive(Deserialize)]
pub struct KvStore {
    pub binding: String,
    pub declared: bool,
    pub keys: u64,
    pub bytes: u64,
    pub writes: u64,
}

#[derive(Deserialize)]
pub struct KvKeyPage {
    pub keys: Vec<Raw<KvKey>>,
    pub cursor: Option<String>,
}

#[derive(Deserialize)]
pub struct KvKey {
    pub name: String,
    pub size: u64,
    pub expires_at: Option<u64>,
}

#[derive(Deserialize)]
pub struct Queues {
    pub queues: Vec<Queue>,
}

#[derive(Deserialize)]
pub struct Queue {
    pub id: String,
    pub name: Option<String>,
    pub declared: bool,
    pub paused: bool,
    pub due: u64,
    pub later: u64,
    pub dead_letters: u64,
    pub sent: u64,
}

#[derive(Deserialize)]
pub struct QueueMessages {
    pub messages: Vec<Raw<QueueMessage>>,
    pub cursor: Option<String>,
}

#[derive(Deserialize)]
pub struct QueueMessage {
    pub id: String,
    pub due_at: u64,
    pub tries: u32,
    pub body: String,
    pub truncated: bool,
    pub from: Option<QueueOrigin>,
}

#[derive(Deserialize)]
pub struct QueueOrigin {
    pub queue: String,
    pub error: String,
}

#[derive(Deserialize)]
pub struct SentMessage {
    pub id: String,
}

#[derive(Deserialize)]
pub struct MessagesChanged {
    pub changed: u64,
}

#[derive(Deserialize)]
pub struct CronJob {
    pub name: String,
    pub schedule: String,
    /// The time zone of the schedule; None: UTC.
    #[serde(default)]
    pub timezone: Option<String>,
    pub paused: bool,
    pub next_run: Option<u64>,
    pub last_run: Option<CronRun>,
}

#[derive(Deserialize)]
pub struct CronRun {
    pub started_at: u64,
    pub took_ms: u64,
    pub attempt: u32,
    pub error: Option<String>,
    pub manual: bool,
}

#[derive(Deserialize)]
pub struct Stats {
    pub totals: StatsTotals,
    pub paths: Vec<PathCount>,
}

#[derive(Deserialize)]
pub struct StatsTotals {
    pub requests: u64,
    pub s2xx: u64,
    pub s3xx: u64,
    pub s4xx: u64,
    pub s5xx: u64,
    pub cold_starts: u64,
    pub p50_ms: Option<f64>,
    pub p95_ms: Option<f64>,
    pub p99_ms: Option<f64>,
    pub cpu_percent: Option<f64>,
    pub cpu_peak_percent: Option<f64>,
    pub mem_bytes: Option<u64>,
    pub mem_peak_bytes: Option<u64>,
}

#[derive(Deserialize)]
pub struct PathCount {
    pub path: String,
    pub requests: u64,
}

/// A key with its value: also a line of `dod kv export`.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KvEntry {
    pub key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// When it isn't text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base64: Option<String>,
    /// ms since the epoch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<u64>,
    /// Or seconds from now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttl: Option<f64>,
}

#[derive(Deserialize)]
pub struct KvEntryPage {
    pub entries: Vec<KvEntry>,
    pub cursor: Option<String>,
}

#[derive(Deserialize)]
pub struct KeysSet {
    pub written: u64,
    pub expired: u64,
}

/// A service from before previews has no such pages, so its 404 says nothing.
fn no_previews(e: String) -> String {
    match e.as_str() {
        "not found" | "" => "the deploy service doesn't know previews yet: update it".into(),
        _ => e,
    }
}

/// What a list is given as is up to the caller: its type here, or for
/// `--json` the `serde_json::Value` the service sent, with all it says.
impl Client {
    pub fn new(api: &str, token: &str) -> Client {
        let agent: Agent = Agent::config_builder()
            .http_status_as_error(false)
            // A big upload may take long, as long as it moves; after it, the
            // service still has to store it.
            .timeout_per_write(Some(Duration::from_secs(60)))
            .timeout_per_read(Some(Duration::from_secs(600)))
            .timeout_global(Some(Duration::from_secs(3600)))
            .build()
            .into();
        Client { api: api.trim_end_matches('/').to_string(), auth: format!("Bearer {token}"), agent }
    }

    pub fn describe(&self) -> &str {
        &self.api
    }

    fn url(&self, path: &str) -> String {
        format!("{}/v1{path}", self.api)
    }

    /// Turns an answer into `T`, or the service's error message.
    fn read<T: DeserializeOwned>(&self, r: Result<ureq::http::Response<ureq::Body>, ureq::Error>) -> Result<Option<T>, String> {
        let mut resp = r.map_err(|e| format!("cannot reach the deploy service at {}: {e}", self.api))?;
        crate::update::server_is(resp.headers());
        let status = resp.status().as_u16();
        if status == 404 {
            return Ok(None);
        }
        if !(200..300).contains(&status) {
            let text = resp.body_mut().read_to_string().unwrap_or_default();
            let msg = serde_json::from_str::<ErrorBody>(&text).map(|e| e.error).unwrap_or(text);
            return Err(match status {
                401 => format!("{} refused your token: run `dod login`", self.api),
                _ => msg,
            });
        }
        if status == 204 {
            return serde_json::from_value(serde_json::Value::Null).map(Some).map_err(|e| e.to_string());
        }
        resp.body_mut().read_json().map(Some).map_err(|e| format!("unexpected answer from {}: {e}", self.api))
    }

    /// Like `read`, with a 404's message as the error.
    fn must<T: DeserializeOwned>(&self, r: Result<ureq::http::Response<ureq::Body>, ureq::Error>) -> Result<T, String> {
        let mut resp = r.map_err(|e| format!("cannot reach the deploy service at {}: {e}", self.api))?;
        if resp.status().as_u16() == 404 {
            let text = resp.body_mut().read_to_string().unwrap_or_default();
            return Err(serde_json::from_str::<ErrorBody>(&text).map(|e| e.error).unwrap_or_else(|_| "not found".into()));
        }
        self.read(Ok(resp)).map(|v| v.expect("404 handled above"))
    }

    fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T, String> {
        self.must(self.agent.get(self.url(path)).header("authorization", &self.auth).call())
    }

    fn send<T: DeserializeOwned>(&self, method: &str, path: &str, body: impl Serialize) -> Result<T, String> {
        let url = self.url(path);
        let r = match method {
            "POST" => self.agent.post(url).header("authorization", &self.auth).send_json(body),
            "PATCH" => self.agent.patch(url).header("authorization", &self.auth).send_json(body),
            _ => self.agent.put(url).header("authorization", &self.auth).send_json(body),
        };
        self.must(r)
    }

    fn delete(&self, path: &str) -> Result<(), String> {
        self.must::<()>(self.agent.delete(self.url(path)).header("authorization", &self.auth).call())
    }

    pub fn me<T: DeserializeOwned>(&self) -> Result<T, String> {
        self.get("/me")
    }

    /// What the nodes run; None from a deploy service older than this.
    pub fn platform(&self) -> Result<Option<Platform>, String> {
        self.read(self.agent.get(self.url("/platform")).header("authorization", &self.auth).call())
    }

    pub fn tokens<T: DeserializeOwned>(&self) -> Result<T, String> {
        self.get("/tokens")
    }

    pub fn create_token(&self, name: &str, t: &NewToken) -> Result<CreatedToken, String> {
        let mut body = json!({ "name": name, "expires_in_days": t.expires });
        // Only when asked: a deploy service from before them ignores these,
        // and would make a wider token.
        if !t.scope.is_empty() {
            body["scopes"] = t.scope.join(" ").into();
        }
        if let Some(team) = &t.team {
            body["team"] = team.as_str().into();
        }
        if let Some(app) = &t.app {
            body["app"] = app.as_str().into();
        }
        self.send("POST", "/tokens", body)
    }

    /// Revokes the token this client uses (`dod logout`).
    pub fn revoke_current(&self) -> Result<(), String> {
        self.delete("/tokens/current")
    }

    pub fn revoke_token(&self, id: i64) -> Result<(), String> {
        self.delete(&format!("/tokens/{id}"))
    }

    pub fn teams<T: DeserializeOwned>(&self) -> Result<T, String> {
        self.get("/teams")
    }

    pub fn create_team(&self, name: &str) -> Result<Team, String> {
        self.send("POST", "/teams", json!({ "name": name }))
    }

    pub fn rename_team(&self, team: &str, name: &str) -> Result<Team, String> {
        self.send("PATCH", &format!("/teams/{}", seg(team)), json!({ "name": name }))
    }

    pub fn delete_team(&self, team: &str) -> Result<(), String> {
        self.delete(&format!("/teams/{}", seg(team)))
    }

    pub fn members<T: DeserializeOwned>(&self, team: &str) -> Result<T, String> {
        self.get(&format!("/teams/{}/members", seg(team)))
    }

    pub fn add_member(&self, team: &str, email: &str, owner: bool) -> Result<Member, String> {
        let role = if owner { "owner" } else { "member" };
        self.send("POST", &format!("/teams/{}/members", seg(team)), json!({ "email": email, "role": role }))
    }

    pub fn remove_member(&self, team: &str, email: &str) -> Result<(), String> {
        self.delete(&format!("/teams/{}/members/{}", seg(team), seg(email)))
    }

    /// Teams that added you and wait for you to accept. None from an older
    /// service, which doesn't ask.
    pub fn invitations<T: DeserializeOwned>(&self) -> Result<T, String> {
        self.get("/team-invitations")
    }

    pub fn accept_team(&self, team: &str) -> Result<Team, String> {
        self.send("POST", &format!("/team-invitations/{}", seg(team)), json!({}))
    }

    pub fn decline_team(&self, team: &str) -> Result<(), String> {
        self.delete(&format!("/team-invitations/{}", seg(team)))
    }

    pub fn apps<T: DeserializeOwned>(&self) -> Result<T, String> {
        self.get("/apps")
    }

    /// None if you have no app with this name (yet).
    pub fn app(&self, name: &str) -> Result<Option<App>, String> {
        self.read(self.agent.get(self.url(&format!("/apps/{}", seg(name)))).header("authorization", &self.auth).call())
    }

    pub fn versions<T: DeserializeOwned>(&self, app: &str) -> Result<T, String> {
        self.get(&format!("/apps/{}/versions", seg(app)))
    }

    pub fn events<T: DeserializeOwned>(&self, app: &str) -> Result<T, String> {
        self.get(&format!("/apps/{}/events", seg(app)))
    }

    /// A page of what `app` printed; `range` is `limit` with `after`.
    pub fn output(&self, app: &str, q: &OutputFilter, range: &str) -> Result<OutputPage, String> {
        let mut path = format!("/apps/{}/output?{range}", seg(app));
        if let Some(s) = &q.search {
            path.push_str("&search=");
            path.push_str(&crate::browser::enc(s));
        }
        if q.errors {
            path.push_str("&kind=problems");
        }
        if let Some(from) = q.from {
            path.push_str(&format!("&from={from}"));
        }
        self.get(&path)
    }

    /// A page of the requests `app` answered, newest first.
    pub fn requests(&self, app: &str, q: &RequestFilter, before: Option<i64>, limit: usize) -> Result<RequestPage, String> {
        let mut path = format!("/apps/{}/logs?limit={limit}", seg(app));
        for (name, v) in [("search", &q.search), ("status", &q.status)] {
            if let Some(v) = v {
                path.push_str(&format!("&{name}={}", seg(v)));
            }
        }
        for (name, v) in [("before", before), ("from", q.from.map(|f| f as i64))] {
            if let Some(v) = v {
                path.push_str(&format!("&{name}={v}"));
            }
        }
        self.get(&path)
    }

    pub fn kv<T: DeserializeOwned>(&self, app: &str) -> Result<T, String> {
        self.get(&format!("/apps/{}/kv", seg(app)))
    }

    pub fn kv_keys(&self, app: &str, store: &str, prefix: Option<&str>, cursor: Option<&str>) -> Result<KvKeyPage, String> {
        self.get(&format!("/apps/{}/kv/{}/keys?{}", seg(app), seg(store), page(prefix, cursor, 1000)))
    }

    pub fn kv_entries(&self, app: &str, store: &str, prefix: Option<&str>, cursor: Option<&str>, limit: u32) -> Result<KvEntryPage, String> {
        self.get(&format!("/apps/{}/kv/{}/entries?{}", seg(app), seg(store), page(prefix, cursor, limit)))
    }

    pub fn kv_set(&self, app: &str, store: &str, entries: &[KvEntry]) -> Result<KeysSet, String> {
        self.send("PUT", &format!("/apps/{}/kv/{}/entries", seg(app), seg(store)), json!({ "entries": entries }))
    }

    pub fn kv_delete(&self, app: &str, store: &str, key: &str) -> Result<(), String> {
        self.delete(&format!("/apps/{}/kv/{}/value?key={}", seg(app), seg(store), seg(key)))
    }

    pub fn queues<T: DeserializeOwned>(&self, app: &str) -> Result<T, String> {
        self.get(&format!("/apps/{}/queues", seg(app)))
    }

    pub fn queue_messages(&self, app: &str, id: &str, cursor: Option<&str>, limit: usize) -> Result<QueueMessages, String> {
        self.get(&format!("/apps/{}/queues/{}/messages?{}", seg(app), seg(id), page(None, cursor, limit as u32)))
    }

    pub fn send_message(&self, app: &str, id: &str, body: &str, delay: f64) -> Result<SentMessage, String> {
        self.send("POST", &format!("/apps/{}/queues/{}/messages", seg(app), seg(id)), json!({ "body": body, "delay": delay }))
    }

    /// `how`: `retry` or `delete`.
    pub fn change_messages(&self, app: &str, id: &str, how: &str, ids: &[String], all: bool) -> Result<MessagesChanged, String> {
        self.send("POST", &format!("/apps/{}/queues/{}/{how}", seg(app), seg(id)), json!({ "ids": ids, "all": all }))
    }

    pub fn pause_queue(&self, app: &str, id: &str, paused: bool) -> Result<(), String> {
        self.send("PATCH", &format!("/apps/{}/queues/{}", seg(app), seg(id)), json!({ "paused": paused }))
    }

    pub fn cron_jobs<T: DeserializeOwned>(&self, app: &str) -> Result<T, String> {
        self.get(&format!("/apps/{}/cron", seg(app)))
    }

    pub fn cron_runs<T: DeserializeOwned>(&self, app: &str, job: &str) -> Result<T, String> {
        self.get(&format!("/apps/{}/cron/{}/runs", seg(app), seg(job)))
    }

    pub fn run_cron(&self, app: &str, job: &str) -> Result<(), String> {
        self.send("POST", &format!("/apps/{}/cron/{}/run", seg(app), seg(job)), json!({}))
    }

    pub fn pause_cron(&self, app: &str, job: &str, paused: bool) -> Result<(), String> {
        self.send("PATCH", &format!("/apps/{}/cron/{}", seg(app), seg(job)), json!({ "paused": paused }))
    }

    pub fn stats<T: DeserializeOwned>(&self, app: &str, range: &str) -> Result<T, String> {
        self.get(&format!("/apps/{}/stats?range={range}", seg(app)))
    }

    /// Uploads the build unless the team has it. Returns true if it uploaded.
    pub fn upload(&self, team: &str, aot: &Path, sha: &str, dart: &str, target: &str) -> Result<bool, String> {
        let path = format!("/teams/{}/builds/{sha}", seg(team));
        let have: Option<serde_json::Value> =
            self.read(self.agent.get(self.url(&path)).header("authorization", &self.auth).call())?;
        if have.is_some() {
            return Ok(false);
        }
        let data = std::fs::read(aot).map_err(|e| format!("{}: {e}", aot.display()))?;
        let r = self
            .agent
            .put(self.url(&path))
            .query("dart", dart)
            .query("target", target)
            .header("authorization", &self.auth)
            .header("content-type", "application/octet-stream")
            .send(&data[..]);
        self.must::<serde_json::Value>(r).map(|_| true)
    }

    /// Uploads a bundle of static files unless the team has it. Ok(true) if
    /// it was uploaded.
    pub fn upload_assets(&self, team: &str, bundle: &Path, sha: &str) -> Result<bool, String> {
        let path = format!("/teams/{}/assets/{sha}", seg(team));
        let have: Option<serde_json::Value> =
            self.read(self.agent.get(self.url(&path)).header("authorization", &self.auth).call())?;
        if have.is_some() {
            return Ok(false);
        }
        let data = std::fs::read(bundle).map_err(|e| format!("{}: {e}", bundle.display()))?;
        let r = self
            .agent
            .put(self.url(&path))
            .header("authorization", &self.auth)
            .header("content-type", "application/x-tar")
            .send(&data[..]);
        self.must::<serde_json::Value>(r).map(|_| true)
    }

    /// Uploads a bundle of native libraries unless the team has it. Ok(true)
    /// if it was uploaded.
    pub fn upload_libs(&self, team: &str, bundle: &Path, sha: &str) -> Result<bool, String> {
        let path = format!("/teams/{}/libs/{sha}", seg(team));
        let have: Option<serde_json::Value> =
            self.read(self.agent.get(self.url(&path)).header("authorization", &self.auth).call())?;
        if have.is_some() {
            return Ok(false);
        }
        let data = std::fs::read(bundle).map_err(|e| format!("{}: {e}", bundle.display()))?;
        let r = self
            .agent
            .put(self.url(&path))
            .header("authorization", &self.auth)
            .header("content-type", "application/x-tar")
            .send(&data[..]);
        self.must::<serde_json::Value>(r).map(|_| true).map_err(|e| {
            if e.contains("404") || e.contains("Not Found") {
                format!("{e} (the deploy service is older than this dod and can't take native libraries: update it)")
            } else {
                e
            }
        })
    }

    pub fn deploy(&self, app: &str, team: &str, d: &Deploy) -> Result<Deployed, String> {
        let mut body = json!(d);
        body["team"] = team.into();
        self.send("POST", &format!("/apps/{}/deploys", seg(app)), body)
    }

    pub fn deploy_preview(&self, app: &str, p: &crate::preview::Wanted, d: &Deploy) -> Result<Deployed, String> {
        let mut body = json!(d);
        body["preview"] = p.name.as_str().into();
        body["shared_data"] = p.share_data.into();
        body["days"] = json!(p.days);
        self.send("POST", &format!("/apps/{}/previews", seg(app)), body).map_err(no_previews)
    }

    pub fn previews<T: DeserializeOwned>(&self, app: &str) -> Result<T, String> {
        self.get(&format!("/apps/{}/previews", seg(app))).map_err(no_previews)
    }

    pub fn promote_preview(&self, app: &str, preview: &str) -> Result<Deployed, String> {
        self.send("POST", &format!("/apps/{}/previews/{}/promote", seg(app), seg(preview)), json!({})).map_err(no_previews)
    }

    pub fn delete_preview(&self, app: &str, preview: &str) -> Result<(), String> {
        self.delete(&format!("/apps/{}/previews/{}", seg(app), seg(preview))).map_err(no_previews)
    }

    pub fn preview_env<T: DeserializeOwned>(&self, app: &str) -> Result<T, String> {
        self.get(&format!("/apps/{}/preview-env", seg(app))).map_err(no_previews)
    }

    pub fn change_preview_env(
        &self,
        app: &str,
        set: &std::collections::BTreeMap<String, String>,
        unset: &[String],
    ) -> Result<EnvChanged, String> {
        self.send("PATCH", &format!("/apps/{}/preview-env", seg(app)), json!({ "set": set, "unset": unset })).map_err(no_previews)
    }

    pub fn rollback(&self, app: &str, version: Option<&str>) -> Result<RolledBack, String> {
        self.send("POST", &format!("/apps/{}/rollback", seg(app)), json!({ "version": version }))
    }

    pub fn restart(&self, app: &str) -> Result<Restarted, String> {
        // The service's own 404 names the app; one from before restarts has no such page.
        self.send("POST", &format!("/apps/{}/restart", seg(app)), json!({})).map_err(|e| match e.as_str() {
            "not found" | "" => "the deploy service can't restart apps yet: update it".into(),
            _ => e,
        })
    }

    pub fn remove(&self, app: &str) -> Result<(), String> {
        self.delete(&format!("/apps/{}/live", seg(app)))
    }

    pub fn erase(&self, app: &str) -> Result<(), String> {
        self.delete(&format!("/apps/{}/data", seg(app)))
    }

    pub fn domains<T: DeserializeOwned>(&self, app: &str) -> Result<T, String> {
        self.get(&format!("/apps/{}/domains", seg(app)))
    }

    pub fn add_domain(&self, app: &str, domain: &str) -> Result<AppDomain, String> {
        self.send("POST", &format!("/apps/{}/domains", seg(app)), serde_json::json!({ "domain": domain }))
    }

    pub fn check_domain(&self, app: &str, domain: &str) -> Result<AppDomain, String> {
        self.send("POST", &format!("/apps/{}/domains/{}/check", seg(app), seg(domain)), serde_json::json!({}))
    }

    pub fn main_domain(&self, app: &str, domain: Option<&str>) -> Result<Vec<AppDomain>, String> {
        self.send("PUT", &format!("/apps/{}/main-domain", seg(app)), serde_json::json!({ "domain": domain }))
    }

    pub fn remove_domain(&self, app: &str, domain: &str) -> Result<(), String> {
        self.delete(&format!("/apps/{}/domains/{}", seg(app), seg(domain)))
    }

    /// Renames an app, moves it to another team, or both.
    pub fn change_app(&self, app: &str, label: Option<&str>, team: Option<&str>) -> Result<App, String> {
        self.send("PATCH", &format!("/apps/{}", seg(app)), json!({ "label": label, "team": team }))
    }

    pub fn delete_app(&self, app: &str) -> Result<(), String> {
        self.delete(&format!("/apps/{}", seg(app)))
    }

    pub fn delete_version(&self, app: &str, version: &str) -> Result<(), String> {
        self.delete(&format!("/apps/{}/versions/{}", seg(app), seg(version)))
    }

    pub fn env<T: DeserializeOwned>(&self, app: &str) -> Result<T, String> {
        self.get(&format!("/apps/{}/env", seg(app)))
    }

    pub fn change_env(
        &self,
        app: &str,
        set: &std::collections::BTreeMap<String, String>,
        unset: &[String],
        team: Option<&str>,
    ) -> Result<EnvChanged, String> {
        let body = json!({ "set": set, "unset": unset, "team": team });
        self.send("PATCH", &format!("/apps/{}/env", seg(app)), body)
    }

    pub fn nodes<T: DeserializeOwned>(&self) -> Result<T, String> {
        self.get("/nodes")
    }

    pub fn create_node(&self, name: &str, allow_http: bool) -> Result<CreatedNode, String> {
        self.send("POST", "/nodes", json!({ "name": name, "allow_http": allow_http }))
    }

    pub fn pause_node(&self, name: &str, paused: bool) -> Result<Node, String> {
        self.send("PATCH", &format!("/nodes/{}", seg(name)), json!({ "paused": paused }))
    }

    pub fn remove_node(&self, name: &str) -> Result<(), String> {
        self.delete(&format!("/nodes/{}", seg(name)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_version_from_before_its_source_was_kept() {
        let version = |more: &str| {
            let v = format!(
                r#"{{"version":"1","build":"","size":0,"deployed_at":"2026-12-24T00:00:00Z","live":true,"settings":{{"limits":[],"env":[]}}{more}}}"#
            );
            serde_json::from_str::<App>(&format!(r#"{{"name":"shop-x","team":"me","live":{v}}}"#)).unwrap().live.unwrap().source
        };
        // Left out by an older service, null from a newer one
        assert_eq!(version(""), Source::default());
        assert_eq!(version(r#","source":null"#), Source::default());
        assert_eq!(version(r#","source":{"commit":"abc","uncommitted":false}"#).commit.as_deref(), Some("abc"));
    }
}
