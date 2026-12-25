use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

/// How logs are written.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum DrainFormat {
    /// OpenTelemetry's OTLP over HTTP, as JSON: most services take it.
    Otlp,
    /// A JSON array with one object per line.
    Json,
}

impl DrainFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            DrainFormat::Otlp => "otlp",
            DrainFormat::Json => "json",
        }
    }

    pub fn parse(s: &str) -> DrainFormat {
        if s == "json" {
            DrainFormat::Json
        } else {
            DrainFormat::Otlp
        }
    }
}

/// Whose drains.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct DrainsOf {
    /// The team's, for its owners. Without it: the server's, with the logs of
    /// every app, for admins.
    pub team: Option<String>,
}

/// A service that logs are sent to.
#[derive(Serialize, ToSchema)]
pub struct LogDrain {
    pub id: i64,
    /// Without what comes after `?`, which can hold a key.
    pub url: String,
    /// The names of the headers it gets; their values aren't shown again.
    pub headers: Vec<String>,
    pub format: DrainFormat,
    /// What apps print, and their starts, stops and crashes.
    pub output: bool,
    /// The request log.
    pub requests: bool,
    pub created_at: DateTime<Utc>,
    /// When something last arrived.
    pub sent_at: Option<DateTime<Utc>>,
    /// Since when nothing arrives; it's tried again until it does.
    pub failing_since: Option<DateTime<Utc>>,
    pub error: Option<String>,
}

fn yes() -> bool {
    true
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewDrain {
    /// The whole address: for `otlp` it usually ends in `/v1/logs`.
    pub url: String,
    pub format: DrainFormat,
    /// Sent with each request, like `Authorization`.
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(default = "yes")]
    pub output: bool,
    #[serde(default = "yes")]
    pub requests: bool,
}
