use chrono::{DateTime, Utc};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DbErr, EntityTrait, IntoActiveModel, PaginatorTrait, QueryFilter, QueryOrder, Set,
};

use crate::auth::token::NewToken;
use crate::entity::token;

pub async fn insert<C: ConnectionTrait>(
    db: &C,
    user_id: i64,
    name: &str,
    t: &NewToken,
    expires_at: Option<DateTime<Utc>>,
    scopes: &str,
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
        ..Default::default()
    }
    .insert(db)
    .await
}

pub async fn by_hash<C: ConnectionTrait>(db: &C, hash: &str) -> Result<Option<token::Model>, DbErr> {
    token::Entity::find().filter(token::Column::Hash.eq(hash)).one(db).await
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

/// Deletes the user's token `id`; false if they have no such token.
pub async fn delete<C: ConnectionTrait>(db: &C, user_id: i64, id: i64) -> Result<bool, DbErr> {
    let r = token::Entity::delete_many()
        .filter(token::Column::Id.eq(id))
        .filter(token::Column::UserId.eq(user_id))
        .exec(db)
        .await?;
    Ok(r.rows_affected > 0)
}
