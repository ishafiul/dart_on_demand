use chrono::{DateTime, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use store::bucket::{Manifest, Source};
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
    /// Where it comes from and who deployed it, last. None for one from
    /// before this was kept.
    pub source: Option<SourceDto>,
}

/// What a deploy said about itself, and who made it.
#[derive(Serialize, ToSchema)]
pub struct SourceDto {
    /// The git commit it was built from, in full.
    pub commit: Option<String>,
    /// The first line of that commit's message.
    pub title: Option<String>,
    /// The project had changes that weren't committed.
    pub uncommitted: bool,
    /// What it was deployed with: `dod deploy -m "..."`.
    pub note: Option<String>,
    /// Who deployed it; none if that account is gone.
    pub by: Option<String>,
    /// Their id, until `by` is looked up.
    #[serde(skip)]
    pub by_id: Option<i64>,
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
            source: m.source.as_ref().map(|s| {
                let some = |v: &String| Some(v.clone()).filter(|v| !v.is_empty());
                SourceDto { commit: some(&s.commit), title: some(&s.title), uncommitted: s.uncommitted, note: some(&s.note), by: None, by_id: s.by }
            }),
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
    /// Have a node start it first. It goes live only if it starts listening;
    /// if not, the answer is a 409 with what it printed.
    #[serde(default)]
    pub check: bool,
    #[serde(flatten)]
    pub source: DeploySource,
}

/// Where a version comes from, for its team to see. All of it may be left
/// out.
#[derive(Deserialize, ToSchema, Clone, Default)]
pub struct DeploySource {
    /// The git commit it was built from (7 to 64 hex digits).
    #[serde(default)]
    pub commit: Option<String>,
    /// The first line of that commit's message.
    #[serde(default)]
    pub title: Option<String>,
    /// The project had changes that weren't committed.
    #[serde(default)]
    pub uncommitted: bool,
    /// What this deploy is about, at most 500 characters.
    #[serde(default)]
    pub note: Option<String>,
}

/// Longer titles are cut.
const MAX_TITLE: usize = 200;
const MAX_NOTE: usize = 500;

/// On one line, without characters that could change how a terminal shows
/// what's around it.
fn one_line(text: Option<String>) -> String {
    let text = text.unwrap_or_default().replace(|c: char| c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'), " ");
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl DeploySource {
    /// As it's kept with the version, deployed by the user `by`.
    pub fn checked(self, by: i64) -> Result<Source, String> {
        let commit = self.commit.unwrap_or_default().to_ascii_lowercase();
        if !commit.is_empty() && !((7..=64).contains(&commit.len()) && commit.bytes().all(|b| b.is_ascii_hexdigit())) {
            return Err(format!("commit {commit:?}: want a git commit's hash, 7 to 64 hex digits"));
        }
        let note = one_line(self.note);
        if note.chars().count() > MAX_NOTE {
            return Err(format!("the message can have at most {MAX_NOTE} characters, it has {}", note.chars().count()));
        }
        let title = one_line(self.title).chars().take(MAX_TITLE).collect();
        Ok(Source { uncommitted: self.uncommitted && !commit.is_empty(), commit, title, note, by: Some(by) })
    }

    /// Of a version that is there already, to deploy it again.
    pub fn of(s: Source) -> DeploySource {
        DeploySource { commit: Some(s.commit), title: Some(s.title), uncommitted: s.uncommitted, note: Some(s.note) }
    }
}

#[derive(Serialize, ToSchema)]
pub struct RestartResult {
    pub app: String,
    pub version: String,
    /// It was running, so its nodes start a new process now. Otherwise its
    /// next request starts one.
    pub running: bool,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_source_is_short_and_on_one_line() {
        let of = |commit: &str, title: &str, note: &str| DeploySource {
            commit: Some(commit.into()),
            title: Some(title.into()),
            uncommitted: true,
            note: Some(note.into()),
        };
        let s = of("ABCDEF1", "Fix\u{1b}[31m it", " two\nlines\u{202e} ").checked(7).unwrap();
        assert_eq!((s.commit.as_str(), s.title.as_str(), s.note.as_str(), s.by), ("abcdef1", "Fix [31m it", "two lines", Some(7)));
        assert!(s.uncommitted && !of("", "", "").checked(7).unwrap().uncommitted, "of no commit");
        assert_eq!(of("", &"é".repeat(300), "").checked(7).unwrap().title.chars().count(), MAX_TITLE);
        for bad in [of("abc", "", ""), of("main", "", ""), of(&"a".repeat(65), "", ""), of("", "", &"x".repeat(501))] {
            assert!(bad.checked(7).is_err());
        }
    }
}
