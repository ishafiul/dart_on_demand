use chrono::{DateTime, Utc};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DbErr, EntityTrait, IntoActiveModel, QueryFilter, Set,
};

use crate::entity::{invite, oauth_code, session, user};

pub async fn insert_session<C: ConnectionTrait>(
    db: &C,
    user_id: i64,
    hash: &str,
    csrf: &str,
    expires_at: DateTime<Utc>,
) -> Result<(), DbErr> {
    session::ActiveModel {
        user_id: Set(user_id),
        hash: Set(hash.into()),
        csrf: Set(csrf.into()),
        created_at: Set(Utc::now()),
        expires_at: Set(expires_at),
        ..Default::default()
    }
    .insert(db)
    .await
    .map(|_| ())
}

pub async fn session<C: ConnectionTrait>(db: &C, hash: &str) -> Result<Option<session::Model>, DbErr> {
    session::Entity::find().filter(session::Column::Hash.eq(hash)).one(db).await
}

pub async fn delete_session<C: ConnectionTrait>(db: &C, hash: &str) -> Result<(), DbErr> {
    session::Entity::delete_many().filter(session::Column::Hash.eq(hash)).exec(db).await.map(|_| ())
}

pub async fn insert_invite<C: ConnectionTrait>(
    db: &C,
    user_id: i64,
    hash: &str,
    expires_at: DateTime<Utc>,
) -> Result<(), DbErr> {
    invite::ActiveModel {
        user_id: Set(user_id),
        hash: Set(hash.into()),
        created_at: Set(Utc::now()),
        expires_at: Set(expires_at),
        used_at: Set(None),
        ..Default::default()
    }
    .insert(db)
    .await
    .map(|_| ())
}

pub async fn invite<C: ConnectionTrait>(db: &C, hash: &str) -> Result<Option<invite::Model>, DbErr> {
    invite::Entity::find().filter(invite::Column::Hash.eq(hash)).one(db).await
}

pub async fn use_invite<C: ConnectionTrait>(db: &C, i: invite::Model) -> Result<(), DbErr> {
    let mut a = i.into_active_model();
    a.used_at = Set(Some(Utc::now()));
    a.update(db).await.map(|_| ())
}

pub async fn set_password<C: ConnectionTrait>(db: &C, u: user::Model, hash: String) -> Result<(), DbErr> {
    let mut a = u.into_active_model();
    a.password_hash = Set(Some(hash));
    a.update(db).await.map(|_| ())
}

pub async fn insert_code<C: ConnectionTrait>(db: &C, c: oauth_code::ActiveModel) -> Result<(), DbErr> {
    c.insert(db).await.map(|_| ())
}

pub async fn code<C: ConnectionTrait>(db: &C, hash: &str) -> Result<Option<oauth_code::Model>, DbErr> {
    oauth_code::Entity::find().filter(oauth_code::Column::Hash.eq(hash)).one(db).await
}

/// Marks a code used; false if it already was (a replay).
pub async fn use_code<C: ConnectionTrait>(db: &C, id: i64) -> Result<bool, DbErr> {
    let r = oauth_code::Entity::update_many()
        .col_expr(oauth_code::Column::UsedAt, Utc::now().into())
        .filter(oauth_code::Column::Id.eq(id))
        .filter(oauth_code::Column::UsedAt.is_null())
        .exec(db)
        .await?;
    Ok(r.rows_affected == 1)
}
