use sea_orm::entity::prelude::*;

/// The GitHub repository an app is deployed from (see `crate::github`).
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "github_repos")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    #[sea_orm(unique)]
    pub app_id: i64,
    /// GitHub's id for it, which stays when it's renamed.
    pub repo_id: i64,
    /// `owner/name`, as it was last seen.
    pub repo: String,
    /// Pushes to it deploy the app itself.
    pub branch: String,
    /// The project's folder in it; empty: all of it.
    pub path: String,
    /// What the workflow runs in that folder before it deploys; empty: nothing.
    pub build: String,
    /// Pull requests, and other branches, may deploy previews.
    pub previews: bool,
    /// The pull request that adds the workflow, once it was made.
    pub pull_request: Option<String>,
    /// Who connected it: its deploys are theirs.
    pub user_id: i64,
    pub created_at: DateTimeUtc,
    /// When a run last got a token.
    pub used_at: Option<DateTimeUtc>,
}

impl ActiveModelBehavior for ActiveModel {}
