use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

/// One entry of the audit log.
#[derive(Serialize, ToSchema)]
pub struct AuditEntry {
    /// Higher is newer.
    pub id: i64,
    pub at: DateTime<Utc>,
    /// `deploy`, `team.member`, `token.create`, ...
    pub action: String,
    pub detail: String,
    /// Who did it. None: the server itself, or someone not signed in.
    pub by: Option<String>,
    /// Their account was deleted since.
    pub by_deleted: bool,
    pub team: Option<String>,
    /// The app's id.
    pub app: Option<String>,
}

/// What entries are about.
#[derive(Clone, Copy, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum About {
    /// To the console and with `dod login`.
    Signins,
    /// Accounts and their passwords.
    People,
    Teams,
    Tokens,
    Secrets,
    Domains,
    /// Machines, updates and backups.
    Server,
    /// Deploys and other changes to apps, and uploads.
    Apps,
    /// Changes to what apps store, made from the console or with `dod`.
    Data,
}

impl About {
    /// Its actions, and how others of its start.
    pub(super) fn actions(self) -> (&'static [&'static str], &'static [&'static str]) {
        match self {
            About::Signins => (&["signin", "login"], &["signin."]),
            About::People => (&[], &["user."]),
            About::Teams => (&["quota", "app.move", "app.adopt"], &["team.", "alerts.", "logs."]),
            About::Tokens => (&[], &["token."]),
            About::Secrets => (&["env"], &[]),
            About::Domains => (&["domains"], &["domain."]),
            About::Server => (&["update", "update.stop", "backup"], &["node.", "github-app."]),
            About::Data => (&[], &["data."]),
            About::Apps => (
                &["deploy", "rollback", "remove", "erase", "version.delete", "build.upload", "assets.upload", "libs.upload"],
                &["app.", "github."],
            ),
        }
    }
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct AuditQuery {
    /// Only entries about this.
    pub about: Option<About>,
    /// Only what the account with this email address did.
    pub by: Option<String>,
    /// Only entries older than the one with this id: the next page.
    pub before: Option<i64>,
}
