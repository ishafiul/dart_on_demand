use sea_orm::entity::prelude::*;

/// A link to set (or reset) a password, made when an admin adds a user.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "invites")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub user_id: i64,
    #[sea_orm(unique)]
    pub hash: String,
    pub created_at: DateTimeUtc,
    pub expires_at: DateTimeUtc,
    pub used_at: Option<DateTimeUtc>,
    /// The admin who made it, and saw it.
    pub created_by: Option<i64>,
}

impl ActiveModelBehavior for ActiveModel {}
