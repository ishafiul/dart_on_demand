use sea_orm::entity::prelude::*;

/// An app name, claimed by a team on its first deploy. What is live is in
/// the bucket (`apps/<name>/current.json`), not here.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "apps")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    #[sea_orm(unique)]
    pub name: String,
    pub team_id: i64,
    pub created_at: DateTimeUtc,
    /// Bumped on every secrets change; written to the bucket so nodes
    /// restart the app. 0: never had secrets.
    pub secrets_rev: i64,
}

impl ActiveModelBehavior for ActiveModel {}
