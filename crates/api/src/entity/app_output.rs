use sea_orm::entity::prelude::*;

/// One line an app printed, or the node said about it (see `crate::live`).
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "app_output")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    /// The node's id for it: a line sent twice is kept once.
    pub line_id: String,
    pub app: String,
    pub node: String,
    /// Unix time in milliseconds.
    pub at: i64,
    pub kind: String,
    pub text: String,
}

impl ActiveModelBehavior for ActiveModel {}
