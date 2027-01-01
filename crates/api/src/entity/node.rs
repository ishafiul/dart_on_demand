use sea_orm::entity::prelude::*;

/// A runtime node allowed to fetch app secrets. Only its token's sha256 is
/// stored.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "nodes")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    #[sea_orm(unique)]
    pub name: String,
    #[sea_orm(unique)]
    pub hash: String,
    pub created_at: DateTimeUtc,
    pub last_seen_at: Option<DateTimeUtc>,
    /// Paused by an admin: its apps are stopped and it serves none.
    pub paused: bool,
    /// The node on the deploy service's own machine: never paused or removed.
    pub main: bool,
    /// The admin who last got its token, if known.
    pub created_by: Option<i64>,
    /// Its id in the bucket, as it last reported.
    pub kv_node: Option<String>,
    /// The public key it shows the other nodes.
    pub peer_key: Option<String>,
    /// Where they reach it: `203.0.113.7:8091`.
    pub peer_address: Option<String>,
}

impl ActiveModelBehavior for ActiveModel {}
