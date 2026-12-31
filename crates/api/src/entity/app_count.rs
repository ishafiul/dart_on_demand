use sea_orm::entity::prelude::*;

/// What one node counted for an app since the app was made, over the node's
/// restarts (see `crate::live::counts`).
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "app_counts")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub app: String,
    #[sea_orm(primary_key, auto_increment = false)]
    pub node: String,
    pub requests: i64,
    pub starts: i64,
    pub crashes: i64,
    pub early_stops: i64,
    /// Unix time in milliseconds.
    pub last_request_at: Option<i64>,
    /// The run of the node counted last (`NodeReport::run`), and what it had
    /// counted then: only what it counts after that is added.
    pub run: String,
    pub run_requests: i64,
    pub run_starts: i64,
    pub run_crashes: i64,
    pub run_early_stops: i64,
}

impl ActiveModelBehavior for ActiveModel {}
