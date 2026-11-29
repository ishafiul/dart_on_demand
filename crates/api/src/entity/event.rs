use sea_orm::entity::prelude::*;

/// The audit log: who did what, when.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "events")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub at: DateTimeUtc,
    pub user_id: Option<i64>,
    pub team_id: Option<i64>,
    pub app: Option<String>,
    /// `deploy`, `rollback`, `token.create`, ...
    pub action: String,
    pub detail: String,
}

impl ActiveModelBehavior for ActiveModel {}
