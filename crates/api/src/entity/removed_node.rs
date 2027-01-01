use sea_orm::entity::prelude::*;

/// A node an admin removed: the others take over what it owns, and it learns
/// that it was removed when it asks with its old token.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "removed_nodes")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub hash: String,
    /// Its id in the bucket, if it reported one.
    pub kv_node: Option<String>,
    pub removed_at: DateTimeUtc,
}

impl ActiveModelBehavior for ActiveModel {}
