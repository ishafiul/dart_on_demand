use chrono::{DateTime, Utc};
use serde::Serialize;
use utoipa::ToSchema;

/// `GET /v1/backups`: how the deploy service's own data is backed up.
#[derive(Serialize, ToSchema, Debug)]
pub struct BackupsDto {
    /// A backup is made every day.
    pub daily: bool,
    /// Where they go: `s3://apps at https://...`, or a folder.
    pub place: String,
    /// That is a folder on the deploy service's own machine: they're lost
    /// with it.
    pub same_machine: bool,
    pub last_at: Option<DateTime<Utc>>,
    /// When the copy of the latest changes was made, which `restore latest`
    /// takes when it's newer. It's made within a minute of a change, unless
    /// backups are on the same machine.
    pub latest_at: Option<DateTime<Utc>>,
    /// Why the latest try failed.
    pub last_error: Option<String>,
    /// They should be daily, but the last one is older than two days.
    pub late: bool,
    /// Someone printed the recovery key (`dod-server backup key`), without
    /// which no backup can be opened.
    pub key_saved: bool,
    /// Newest first.
    pub backups: Vec<BackupDto>,
}

#[derive(Serialize, ToSchema, Debug)]
pub struct BackupDto {
    /// For `dod-server restore <name>`.
    pub name: String,
    pub made_at: DateTime<Utc>,
    /// Made with the recovery key in use. Others need the key they were made with.
    pub current_key: bool,
}
