use chrono::{DateTime, Utc};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DbErr, EntityTrait, IntoActiveModel, PaginatorTrait, QueryFilter, QueryOrder, Set,
    Unchanged,
};

use crate::auth::token::NewToken;
use crate::auth::Only;
use crate::entity::token;

#[allow(clippy::too_many_arguments)]
pub async fn insert<C: ConnectionTrait>(
    db: &C,
    user_id: i64,
    name: &str,
    t: &NewToken,
    expires_at: Option<DateTime<Utc>>,
    scopes: &str,
    parent_id: Option<i64>,
    only: Option<Only>,
) -> Result<token::Model, DbErr> {
    token::ActiveModel {
        user_id: Set(user_id),
        name: Set(name.to_string()),
        hash: Set(t.hash.clone()),
        prefix: Set(t.prefix.clone()),
        created_at: Set(Utc::now()),
        last_used_at: Set(None),
        expires_at: Set(expires_at),
        scopes: Set(scopes.to_string()),
        parent_id: Set(parent_id),
        team_id: Set(only.as_ref().map(|o| o.team_id)),
        app: Set(only.and_then(|o| o.app)),
        github_repo_id: Set(None),
        previews_only: Set(false),
        ..Default::default()
    }
    .insert(db)
    .await
}

/// Makes a new token one of a workflow run.
pub async fn for_run<C: ConnectionTrait>(db: &C, id: i64, github_repo_id: i64, previews_only: bool) -> Result<(), DbErr> {
    let t = token::ActiveModel { id: Unchanged(id), github_repo_id: Set(Some(github_repo_id)), previews_only: Set(previews_only), ..Default::default() };
    t.update(db).await.map(|_| ())
}

pub async fn by_hash<C: ConnectionTrait>(db: &C, hash: &str) -> Result<Option<token::Model>, DbErr> {
    token::Entity::find().filter(token::Column::Hash.eq(hash)).one(db).await
}

pub async fn by_id<C: ConnectionTrait>(db: &C, id: i64) -> Result<Option<token::Model>, DbErr> {
    token::Entity::find_by_id(id).one(db).await
}

pub async fn for_user<C: ConnectionTrait>(db: &C, user_id: i64) -> Result<Vec<token::Model>, DbErr> {
    token::Entity::find().filter(token::Column::UserId.eq(user_id)).order_by_asc(token::Column::Id).all(db).await
}

pub async fn touch<C: ConnectionTrait>(db: &C, t: token::Model) -> Result<(), DbErr> {
    let mut a = t.into_active_model();
    a.last_used_at = Set(Some(Utc::now()));
    a.update(db).await.map(|_| ())
}

pub async fn count<C: ConnectionTrait>(db: &C, user_id: i64) -> Result<u64, DbErr> {
    token::Entity::find().filter(token::Column::UserId.eq(user_id)).count(db).await
}

/// Deletes the user's tokens, except `keep`.
pub async fn delete_others<C: ConnectionTrait>(db: &C, user_id: i64, keep: i64) -> Result<(), DbErr> {
    let theirs = token::Entity::delete_many().filter(token::Column::UserId.eq(user_id));
    theirs.filter(token::Column::Id.ne(keep)).exec(db).await.map(|_| ())
}

/// Deletes the user's token `id`, the tokens made with it, and those made
/// with them. How many; 0 if they have no such token.
pub async fn delete<C: ConnectionTrait>(db: &C, user_id: i64, id: i64) -> Result<u64, DbErr> {
    let theirs = for_user(db, user_id).await?;
    let mut ids: Vec<i64> = theirs.iter().filter(|t| t.id == id).map(|t| t.id).collect();
    let mut at = 0;
    while let Some(parent) = ids.get(at).copied() {
        let made: Vec<i64> = theirs.iter().filter(|t| t.parent_id == Some(parent) && !ids.contains(&t.id)).map(|t| t.id).collect();
        ids.extend(made);
        at += 1;
    }
    let r = token::Entity::delete_many().filter(token::Column::Id.is_in(ids)).exec(db).await?;
    Ok(r.rows_affected)
}

/// Tokens for one app follow it to its new team; those of people who aren't
/// in that team reach nothing there.
pub async fn move_app<C: ConnectionTrait>(db: &C, app: &str, team_id: i64) -> Result<(), DbErr> {
    let theirs = token::Entity::update_many().filter(token::Column::App.eq(app));
    theirs.col_expr(token::Column::TeamId, team_id.into()).exec(db).await.map(|_| ())
}

/// Deletes the tokens for one app, which is gone.
pub async fn delete_for_app<C: ConnectionTrait>(db: &C, app: &str) -> Result<(), DbErr> {
    token::Entity::delete_many().filter(token::Column::App.eq(app)).exec(db).await.map(|_| ())
}
