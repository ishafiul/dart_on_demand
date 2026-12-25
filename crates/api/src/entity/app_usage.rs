use sea_orm::entity::prelude::*;

/// What an app stores and wrote, as nodes last said: kept for when no node
/// has it in memory (it was not asked for since a restart, or is offline).
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "app_usage")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub app_id: i64,
    pub stored_bytes: i64,
    /// KV and durable object writes in `month` (`2026-12`).
    pub kv_writes: i64,
    pub month: String,
}

impl ActiveModelBehavior for ActiveModel {}
