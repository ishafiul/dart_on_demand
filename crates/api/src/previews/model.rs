use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::apps::model::{DeployResult, DeploySource, VersionDto};

/// How many days a preview stays after its last deploy, unless it says.
pub const DAYS: u32 = 7;
pub const MOST_DAYS: u32 = 90;

#[derive(Deserialize, ToSchema)]
pub struct DeployPreview {
    /// What it's called, unique for the app: `pr-12`. Lower-case letters,
    /// digits and `-`, at most 30. Deploying to the same name again changes
    /// that preview.
    pub preview: String,
    /// sha256 of a build this team uploaded; empty for a static site.
    #[serde(default)]
    pub build: String,
    /// The app's settings file (TOML); empty for defaults.
    #[serde(default)]
    pub settings: String,
    /// sha256 of its static files' bundle.
    #[serde(default)]
    pub assets: Option<String>,
    /// sha256 of its native libraries' bundle.
    #[serde(default)]
    pub libs: Option<String>,
    /// Use the app's secrets and KV stores. Otherwise the preview starts with
    /// empty stores, and only the variables set for previews.
    #[serde(default)]
    pub shared_data: bool,
    /// Days until it's deleted, from now (1 to 90; default 7).
    #[serde(default)]
    pub days: Option<u32>,
    /// Have a node start it first. It goes live only if it starts listening;
    /// if not, the answer is a 409 with what it printed.
    #[serde(default)]
    pub check: bool,
    #[serde(flatten)]
    pub source: DeploySource,
}

#[derive(Serialize, ToSchema)]
pub struct PreviewDeployed {
    #[serde(flatten)]
    pub deployed: DeployResult,
    pub preview: String,
    pub expires_at: DateTime<Utc>,
    /// Variables the app has and this preview doesn't.
    pub missing_env: Vec<String>,
}

#[derive(Serialize, ToSchema)]
pub struct PreviewDto {
    /// `pr-12`.
    pub preview: String,
    /// Its id, to look at its logs and numbers like any app's.
    pub app: String,
    /// What it's called among the team's apps: `shop--pr-12`.
    pub label: String,
    /// None: it was taken offline.
    pub live: Option<VersionDto>,
    pub url: Option<String>,
    pub shared_data: bool,
    pub expires_at: Option<DateTime<Utc>>,
}
