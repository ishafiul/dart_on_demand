use sea_orm::entity::prelude::*;

/// One env variable of an app, encrypted with the app's key
/// ([`super::app_key`]). The plain value is never stored.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "secrets")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub app_id: i64,
    pub name: String,
    /// AES-256-GCM: 12-byte nonce, then ciphertext and tag.
    pub sealed: Vec<u8>,
    pub updated_at: DateTimeUtc,
    pub updated_by: Option<i64>,
}

impl ActiveModelBehavior for ActiveModel {}
