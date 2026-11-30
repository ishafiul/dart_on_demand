use sea_orm::entity::prelude::*;

/// One app's requests in one minute on one node (see `crate::live`).
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "app_minutes")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub app: String,
    pub node: String,
    /// Unix time of the minute's start, in seconds.
    pub minute: i64,
    pub requests: i64,
    pub s2xx: i64,
    pub s3xx: i64,
    pub s4xx: i64,
    pub s5xx: i64,
    pub cold_starts: i64,
    pub cpu_micros: i64,
    pub cpu_samples: i64,
    /// JSON: requests per latency bucket (`live::model::LATENCY_BUCKETS_MS`).
    pub latency: String,
    /// JSON: requests per path (the busiest 50).
    pub paths: String,
    pub other_paths: i64,
}

impl ActiveModelBehavior for ActiveModel {}
