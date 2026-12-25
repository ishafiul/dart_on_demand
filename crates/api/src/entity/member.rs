use sea_orm::entity::prelude::*;

/// A user in a team. `role` is "owner" (manages members) or "member".
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "members")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub team_id: i64,
    #[sea_orm(primary_key, auto_increment = false)]
    pub user_id: i64,
    pub role: String,
    pub created_at: DateTimeUtc,
    /// Not in the team until they accept.
    pub pending: bool,
}

impl ActiveModelBehavior for ActiveModel {}
