use sea_orm::entity::prelude::*;

/// One request, without headers (see `crate::live`), kept 7 days.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "request_logs")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub request_id: String,
    pub app: String,
    pub node: String,
    /// Unix time in milliseconds.
    pub at: i64,
    pub method: String,
    pub path: String,
    pub status: i32,
    pub micros: i64,
    pub cpu_micros: Option<i64>,
    pub mem_bytes: Option<i64>,
    pub note: String,
    pub client_ip: Option<String>,
    pub http_version: Option<String>,
    pub host: Option<String>,
    pub user_agent: Option<String>,
    pub referer: Option<String>,
    pub country: Option<String>,
    pub request_bytes: Option<i64>,
    pub response_bytes: i64,
    pub content_type: Option<String>,
}

impl ActiveModelBehavior for ActiveModel {}
