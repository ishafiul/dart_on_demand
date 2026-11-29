use sea_orm::entity::prelude::*;

/// An app's data key, encrypted with the service's master key
/// (`API_SECRET_KEY`): envelope encryption.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "app_keys")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub app_id: i64,
    /// AES-256-GCM: 12-byte nonce, then the wrapped key and tag.
    pub wrapped: Vec<u8>,
    pub created_at: DateTimeUtc,
}

impl ActiveModelBehavior for ActiveModel {}
