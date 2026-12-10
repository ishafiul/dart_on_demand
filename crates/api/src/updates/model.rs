use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// `GET /v1/updates`: this server's release, the latest one, and the
/// update in progress.
#[derive(Serialize, ToSchema, Debug)]
pub struct UpdatesDto {
    /// The release this deploy service runs, like `v0.3.0` (`0.0.1-dev` for
    /// a development build).
    pub current: String,
    /// The latest release, once checked; none while checks are off.
    pub latest: Option<String>,
    /// `latest` is newer than `current`.
    pub available: bool,
    pub checked_at: Option<DateTime<Utc>>,
    /// Why the last check failed.
    pub check_error: Option<String>,
    /// The release every machine is being updated to.
    pub target: Option<String>,
    pub target_set_at: Option<DateTime<Utc>>,
}

/// `POST /v1/updates`.
#[derive(Deserialize, ToSchema)]
pub struct StartUpdate {
    /// The release to update to: the latest one.
    pub version: String,
}
