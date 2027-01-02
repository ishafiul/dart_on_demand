use chrono::{DateTime, Utc};
use sea_orm::{ActiveModelTrait, ColumnTrait, ConnectionTrait, DbErr, EntityTrait, QueryFilter, Set, Unchanged};

use crate::entity::{github_repo, token};

pub async fn of_app<C: ConnectionTrait>(db: &C, app_id: i64) -> Result<Option<github_repo::Model>, DbErr> {
    github_repo::Entity::find().filter(github_repo::Column::AppId.eq(app_id)).one(db).await
}

/// The apps deployed from a repository.
pub async fn of_repo<C: ConnectionTrait>(db: &C, repo_id: i64) -> Result<Vec<github_repo::Model>, DbErr> {
    github_repo::Entity::find().filter(github_repo::Column::RepoId.eq(repo_id)).all(db).await
}

pub struct New<'a> {
    pub app_id: i64,
    pub repo_id: i64,
    pub repo: &'a str,
    pub branch: &'a str,
    pub path: &'a str,
    pub build: &'a str,
    pub previews: bool,
    pub user_id: i64,
}

/// Connects the app to a repository, in place of the one it had.
pub async fn connect<C: ConnectionTrait>(db: &C, n: New<'_>) -> Result<github_repo::Model, DbErr> {
    if let Some(old) = of_app(db, n.app_id).await? {
        disconnect(db, old.id).await?;
    }
    github_repo::ActiveModel {
        app_id: Set(n.app_id),
        repo_id: Set(n.repo_id),
        repo: Set(n.repo.to_string()),
        branch: Set(n.branch.to_string()),
        path: Set(n.path.to_string()),
        build: Set(n.build.to_string()),
        previews: Set(n.previews),
        pull_request: Set(None),
        user_id: Set(n.user_id),
        created_at: Set(Utc::now()),
        used_at: Set(None),
        ..Default::default()
    }
    .insert(db)
    .await
}

/// With the tokens its runs have.
pub async fn disconnect<C: ConnectionTrait>(db: &C, id: i64) -> Result<(), DbErr> {
    token::Entity::delete_many().filter(token::Column::GithubRepoId.eq(id)).exec(db).await?;
    github_repo::Entity::delete_by_id(id).exec(db).await.map(|_| ())
}

pub async fn change<C: ConnectionTrait>(db: &C, id: i64, branch: &str, path: &str, build: &str, previews: bool) -> Result<(), DbErr> {
    let a = github_repo::ActiveModel {
        id: Unchanged(id),
        branch: Set(branch.to_string()),
        path: Set(path.to_string()),
        build: Set(build.to_string()),
        previews: Set(previews),
        ..Default::default()
    };
    a.update(db).await.map(|_| ())
}

pub async fn set_pull_request<C: ConnectionTrait>(db: &C, id: i64, url: Option<String>) -> Result<(), DbErr> {
    github_repo::ActiveModel { id: Unchanged(id), pull_request: Set(url), ..Default::default() }.update(db).await.map(|_| ())
}

/// A run got a token; the repository is called `repo` now.
pub async fn used<C: ConnectionTrait>(db: &C, id: i64, repo: &str) -> Result<(), DbErr> {
    let a = github_repo::ActiveModel { id: Unchanged(id), repo: Set(repo.to_string()), used_at: Set(Some(Utc::now())), ..Default::default() };
    a.update(db).await.map(|_| ())
}

/// Deletes runs' tokens that are over. How many.
pub(crate) async fn drop_old_tokens<C: ConnectionTrait>(db: &C, now: DateTime<Utc>) -> Result<u64, DbErr> {
    let over = token::Entity::delete_many().filter(token::Column::GithubRepoId.is_not_null()).filter(token::Column::ExpiresAt.lt(now));
    Ok(over.exec(db).await?.rows_affected)
}
