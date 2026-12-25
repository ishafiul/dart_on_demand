use sea_orm::entity::prelude::*;

/// Another service that apps' logs are sent to (see `crate::drains`).
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "log_drains")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    /// Whose apps' logs; None: every app's, for the server's admins.
    pub team_id: Option<i64>,
    /// `otlp` or `json`.
    pub format: String,
    /// Its address and headers, as JSON sealed with the master key.
    pub target: Vec<u8>,
    /// What apps print, and what nodes say about them.
    pub output: bool,
    /// The request log.
    pub requests: bool,
    /// The last rows that arrived.
    pub output_id: i64,
    pub request_id: i64,
    pub created_at: DateTimeUtc,
    /// When something last arrived there.
    pub sent_at: Option<DateTimeUtc>,
    /// Since when nothing does, and why.
    pub failing_since: Option<DateTimeUtc>,
    pub error: Option<String>,
}

impl ActiveModelBehavior for ActiveModel {}
