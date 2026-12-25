use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// An env variable, without its value.
#[derive(Serialize, ToSchema)]
pub struct EnvVar {
    pub name: String,
    pub updated_at: DateTime<Utc>,
    /// Who set it last.
    pub updated_by: Option<String>,
}

/// One change to an app's env: one restart, however many variables.
#[derive(Deserialize, ToSchema)]
pub struct EnvChange {
    /// Variables to add or replace.
    #[serde(default)]
    pub set: BTreeMap<String, String>,
    /// Variables to remove.
    #[serde(default)]
    pub unset: Vec<String>,
    /// The team that gets the app, if this is its first use (as with a
    /// first deploy). Default: your only team.
    pub team: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub struct EnvChanged {
    pub app: String,
    /// The app's secrets revision now.
    pub revision: i64,
    /// Names that were asked to be removed but weren't set.
    pub not_set: Vec<String>,
    /// True if the app is live: nodes restart it with the new env.
    pub restarting: bool,
    pub vars: Vec<EnvVar>,
}

/// A change to the variables for an app's previews.
#[derive(Deserialize, ToSchema)]
pub struct PreviewEnvChange {
    /// Variables to add or replace.
    #[serde(default)]
    pub set: BTreeMap<String, String>,
    /// Variables to remove.
    #[serde(default)]
    pub unset: Vec<String>,
}

#[derive(Serialize, ToSchema)]
pub struct PreviewEnvChanged {
    /// Names that were asked to be removed but weren't set.
    pub not_set: Vec<String>,
    pub vars: Vec<EnvVar>,
}

/// What a node gets: the values.
#[derive(Serialize, ToSchema)]
pub struct NodeEnv {
    pub app: String,
    pub revision: i64,
    pub env: BTreeMap<String, String>,
}

/// `GET /v1/node/env-key`.
#[derive(Serialize, ToSchema)]
pub struct EnvKey {
    /// 64 hex digits.
    pub key: String,
}
