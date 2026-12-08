use sea_orm::entity::prelude::*;

/// A bundle of native libraries a team uploaded with a build: what its
/// packages' build hooks made. The bucket stores each bundle once by hash; a
/// team may deploy only bundles it uploaded itself.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "lib_bundles")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub team_id: i64,
    pub sha256: String,
    pub size: i64,
    pub files: i64,
    pub created_at: DateTimeUtc,
}

impl ActiveModelBehavior for ActiveModel {}
