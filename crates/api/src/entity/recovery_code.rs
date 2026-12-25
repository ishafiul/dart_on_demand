use sea_orm::entity::prelude::*;

/// A code that stands in for the authenticator app once. Deleted when used.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "recovery_codes")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub user_id: i64,
    /// Its sha256; the code itself is shown only once.
    pub hash: String,
}

impl ActiveModelBehavior for ActiveModel {}
