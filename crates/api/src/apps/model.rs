use chrono::{DateTime, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use store::bucket::Manifest;
use utoipa::{IntoParams, ToSchema};

use crate::entity::{asset_bundle, build, lib_bundle};

fn at(secs: u64) -> DateTime<Utc> {
    Utc.timestamp_opt(secs as i64, 0).single().unwrap_or_default()
}

#[derive(Serialize, ToSchema)]
pub struct AppDto {
    /// Its id, unique on the server and part of its address: `shop-k3f9x2`
    /// (apps from before ids have their name).
    pub name: String,
    /// What its team calls it: `shop`. Unique in the team.
    pub label: String,
    pub team: String,
    /// What's serving now; none if the app was removed.
    pub live: Option<VersionDto>,
    /// Where it's reached, when the service knows (`API_APP_URL`).
    pub url: Option<String>,
    /// What the nodes report now: serving, idle or stopped, CPU, memory.
    pub runtime: Option<crate::live::model::AppLive>,
    /// Set for a preview of another app.
    pub preview: Option<PreviewOf>,
}

/// What an app that is a preview belongs to.
#[derive(Serialize, ToSchema)]
pub struct PreviewOf {
    /// The app's id: `shop-k3f9x2`.
    pub app: String,
    /// What its team calls that app.
    pub label: String,
    /// The preview's name: `pr-12`.
    pub name: String,
    /// It uses the app's secrets and KV stores.
    pub shared_data: bool,
    /// When it's deleted, unless it's deployed again.
    pub expires_at: Option<DateTime<Utc>>,
}

/// One deployed version. Env values are never returned, only their names.
#[derive(Serialize, ToSchema)]
pub struct VersionDto {
    pub version: String,
    /// sha256 of the build; empty for a static site.
    pub build: String,
    pub size: u64,
    pub deployed_at: DateTime<Utc>,
    pub dart: String,
    pub target: String,
    pub live: bool,
    pub settings: SettingsSummary,
    /// sha256 of its static files' bundle, if it has one.
    pub assets: Option<String>,
    /// sha256 of its native libraries' bundle, if it has one.
    pub libs: Option<String>,
    /// A single-page app: pages no file has get `index.html`.
    pub spa: bool,
}

#[derive(Serialize, ToSchema)]
pub struct SettingsSummary {
    /// Limits that were set (`memory`, `cpu`, ...).
    pub limits: Vec<String>,
    /// Names of env variables.
    pub env: Vec<String>,
    /// Its `[[kv]]` stores' bindings.
    pub kv: Vec<String>,
    /// Its `[[durable_objects]]` namespaces' bindings.
    pub durable_objects: Vec<String>,
    /// Its `[[queue]]`s' names.
    pub queues: Vec<String>,
    /// Its `[[cron]]` jobs' names.
    pub cron: Vec<String>,
}

impl SettingsSummary {
    pub fn of(text: &str) -> SettingsSummary {
        let t = text.parse::<toml::Table>().unwrap_or_default();
        let limits = t.keys().filter(|k| *k != "env").cloned().collect();
        let env = match t.get("env") {
            Some(toml::Value::Table(e)) => e.keys().cloned().collect(),
            _ => Vec::new(),
        };
        let names = |section: &str, key: &str| match t.get(section) {
            Some(toml::Value::Array(a)) => a.iter().filter_map(|e| e.get(key)?.as_str().map(String::from)).collect(),
            _ => Vec::new(),
        };
        SettingsSummary {
            limits,
            env,
            kv: names("kv", "binding"),
            durable_objects: names("durable_objects", "binding"),
            queues: names("queue", "name"),
            cron: names("cron", "name"),
        }
    }
}

impl VersionDto {
    pub fn of(m: &Manifest, live: bool) -> VersionDto {
        VersionDto {
            version: m.version.clone(),
            build: m.build.clone(),
            size: m.size,
            deployed_at: at(m.deployed_at),
            dart: m.dart.clone(),
            target: m.target.clone(),
            live,
            settings: SettingsSummary::of(&m.settings),
            assets: Some(m.assets.clone()).filter(|a| !a.is_empty()),
            libs: Some(m.libs.clone()).filter(|l| !l.is_empty()),
            spa: m.spa,
        }
    }
}

#[derive(Serialize, ToSchema)]
pub struct BuildDto {
    pub sha256: String,
    pub size: i64,
    pub dart: String,
    pub target: String,
    pub uploaded_at: DateTime<Utc>,
}

impl From<build::Model> for BuildDto {
    fn from(b: build::Model) -> BuildDto {
        BuildDto { sha256: b.sha256, size: b.size, dart: b.dart, target: b.target, uploaded_at: b.created_at }
    }
}

/// A bundle of static files a team uploaded.
#[derive(Serialize, ToSchema)]
pub struct AssetsDto {
    pub sha256: String,
    pub size: i64,
    pub files: i64,
    pub uploaded_at: DateTime<Utc>,
}

impl From<asset_bundle::Model> for AssetsDto {
    fn from(a: asset_bundle::Model) -> AssetsDto {
        AssetsDto { sha256: a.sha256, size: a.size, files: a.files, uploaded_at: a.created_at }
    }
}

/// A bundle of native libraries a team uploaded.
#[derive(Serialize, ToSchema)]
pub struct LibsDto {
    pub sha256: String,
    pub size: i64,
    pub files: i64,
    pub uploaded_at: DateTime<Utc>,
}

impl From<lib_bundle::Model> for LibsDto {
    fn from(l: lib_bundle::Model) -> LibsDto {
        LibsDto { sha256: l.sha256, size: l.size, files: l.files, uploaded_at: l.created_at }
    }
}

/// What the build was compiled with; nodes refuse builds for another
/// Dart version or platform.
#[derive(Deserialize, IntoParams)]
pub struct BuildQuery {
    /// Dart SDK version, `3.10.4`.
    #[serde(default)]
    pub dart: String,
    /// `<os>-<arch>`: `linux-x64`, `macos-arm64`.
    #[serde(default)]
    pub target: String,
}

#[derive(Deserialize, ToSchema, Clone, Default)]
pub struct DeployRequest {
    /// sha256 of a build this team uploaded. Empty for a static site, which
    /// is only its static files (`assets`) and never runs a process.
    #[serde(default)]
    pub build: String,
    /// The app's settings file (TOML: limits and `[env]`); empty for defaults.
    #[serde(default)]
    pub settings: String,
    /// The team that gets the app on its first deploy. Default: your only team.
    pub team: Option<String>,
    /// sha256 of a bundle of static files this team uploaded, served with
    /// this version. None: no static files.
    #[serde(default)]
    pub assets: Option<String>,
    /// sha256 of a bundle of native libraries this team uploaded, loaded by
    /// this version's build. None: none.
    #[serde(default)]
    pub libs: Option<String>,
}

/// What to change; what's left out stays.
#[derive(Deserialize, ToSchema)]
pub struct ChangeApp {
    /// What its team calls it. Its id and address stay.
    #[serde(default)]
    pub label: Option<String>,
    /// The team it goes to, with its versions, secrets, domains and data.
    #[serde(default)]
    pub team: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub struct DeployResult {
    /// The app's id: `shop-k3f9x2`.
    pub app: String,
    /// What the team calls it: `shop`.
    pub label: String,
    pub team: String,
    pub version: String,
    /// The version that was live before.
    pub previous: Option<String>,
    /// True on the app's first deploy.
    pub created: bool,
    /// Where the app is reached, when the service knows (`API_APP_URL`).
    pub url: Option<String>,
}

#[derive(Deserialize, ToSchema, Default)]
pub struct RollbackRequest {
    /// A version or a prefix of one; default the one before the live one.
    pub version: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub struct RollbackResult {
    pub app: String,
    pub version: String,
    pub previous: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub struct EventDto {
    pub at: DateTime<Utc>,
    /// `deploy`, `rollback`, `remove`.
    pub action: String,
    pub detail: String,
    /// Who did it.
    pub by: Option<String>,
}
