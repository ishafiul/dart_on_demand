use sea_orm::entity::prelude::*;

/// An app, made by its team's first deploy of its label. What is live is in
/// the bucket (`apps/<name>/current.json`), not here.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "apps")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    /// Its id, unique on the server: its address (`<name>.example.com`),
    /// and its key in the bucket and on nodes. A new app's is its label and
    /// a random suffix (`shop-k3f9x2`), so teams can use the same label.
    #[sea_orm(unique)]
    pub name: String,
    /// What its team calls it (`shop`, from pubspec.yaml), unique in the team.
    pub label: String,
    pub team_id: i64,
    pub created_at: DateTimeUtc,
    /// Bumped on every secrets change; written to the bucket so nodes
    /// restart the app. 0: never had secrets.
    pub secrets_rev: i64,
}

impl ActiveModelBehavior for ActiveModel {}
