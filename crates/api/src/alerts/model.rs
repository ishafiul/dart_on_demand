use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

/// What kind of problem it is.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum AlertKind {
    /// A node is offline.
    Node,
    /// An app keeps crashing.
    Crash,
    /// An app answers many requests with an error.
    Errors,
    /// A team or an app can't store, write or send more.
    Limit,
    /// A domain has no valid certificate, or soon won't.
    Https,
    /// Backups of the server fail, or aren't made.
    Backup,
}

impl AlertKind {
    pub const ALL: [AlertKind; 6] =
        [AlertKind::Node, AlertKind::Crash, AlertKind::Errors, AlertKind::Limit, AlertKind::Https, AlertKind::Backup];

    pub fn as_str(self) -> &'static str {
        match self {
            AlertKind::Node => "node",
            AlertKind::Crash => "crash",
            AlertKind::Errors => "errors",
            AlertKind::Limit => "limit",
            AlertKind::Https => "https",
            AlertKind::Backup => "backup",
        }
    }

    pub fn parse(s: &str) -> Option<AlertKind> {
        AlertKind::ALL.into_iter().find(|k| k.as_str() == s)
    }
}

/// A problem that started, and may be over.
#[derive(Serialize, ToSchema)]
pub struct AlertDto {
    /// Higher is newer.
    pub id: i64,
    pub kind: AlertKind,
    /// `shop keeps crashing`.
    pub title: String,
    /// What is known about it, from when it started.
    pub detail: String,
    /// None: the server's, for its admins.
    pub team: Option<String>,
    /// The app's id.
    pub app: Option<String>,
    pub started_at: DateTime<Utc>,
    /// When it was last found: some minutes ago, it may be over.
    pub seen_at: DateTime<Utc>,
    /// None: it isn't over.
    pub ended_at: Option<DateTime<Utc>>,
}

#[derive(Serialize, ToSchema)]
pub struct AlertsDto {
    /// Newest first.
    pub now: Vec<AlertDto>,
    /// Over: the last 100 of the past 30 days.
    pub earlier: Vec<AlertDto>,
}

/// Whose alerts.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct AlertsOf {
    /// Only this team's. Without it: every team's you're in, and for admins
    /// the server's.
    pub team: Option<String>,
}

/// Whose settings.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct SettingsOf {
    /// The team's, for its owners. Without it: the server's, for admins.
    pub team: Option<String>,
}

/// Who is told about alerts.
#[derive(Serialize, ToSchema)]
pub struct AlertSettings {
    /// They are emailed to `to`.
    pub email: bool,
    /// The server can send email (`API_SMTP_HOST`).
    pub can_email: bool,
    pub to: Vec<String>,
    pub webhooks: Vec<AlertWebhook>,
}

/// An address that gets a message for each alert.
#[derive(Serialize, ToSchema)]
pub struct AlertWebhook {
    pub id: i64,
    /// Where it leads: the rest of the address isn't shown again, since who
    /// has it can post there.
    pub host: String,
    /// The end of the address, to tell two apart.
    pub ending: String,
    pub created_at: DateTime<Utc>,
    /// When a message was last sent there.
    pub last_at: Option<DateTime<Utc>>,
    /// Why that one didn't arrive.
    pub last_error: Option<String>,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ChangeAlerts {
    pub email: bool,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewWebhook {
    /// Slack's and Discord's get messages in their format, others JSON.
    pub url: String,
}
