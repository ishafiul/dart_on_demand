use sea_orm::entity::prelude::*;

/// A team's quotas, or with `team_id` 0 those of teams without their own.
/// Null: not set here; -1: no limit.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "team_quotas")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub team_id: i64,
    pub apps: Option<i64>,
    pub memory_mb: Option<i64>,
    pub builds_mb: Option<i64>,
    pub stored_mb: Option<i64>,
    pub kv_writes: Option<i64>,
}

impl ActiveModelBehavior for ActiveModel {}
