use sea_orm::entity::prelude::*;

/// A build a team uploaded. The bucket stores each build once by hash; a
/// team may deploy only builds it uploaded itself.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "builds")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub team_id: i64,
    pub sha256: String,
    pub size: i64,
    pub dart: String,
    pub target: String,
    pub created_at: DateTimeUtc,
}

impl ActiveModelBehavior for ActiveModel {}
