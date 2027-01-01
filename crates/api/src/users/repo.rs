use std::collections::HashMap;

use chrono::{DateTime, Utc};
use sea_orm::sea_query::OnConflict;
use sea_orm::{ActiveModelTrait, ColumnTrait, ConnectionTrait, DbErr, EntityTrait, PaginatorTrait, QueryFilter, QueryOrder, Set};

use crate::entity::{email_change, invite, member, oauth_code, session, token, user};

pub async fn by_id<C: ConnectionTrait>(db: &C, id: i64) -> Result<Option<user::Model>, DbErr> {
    user::Entity::find_by_id(id).one(db).await
}

/// The addresses of these accounts, by id; those that are gone are left out.
pub async fn emails<C: ConnectionTrait>(db: &C, ids: impl IntoIterator<Item = i64>) -> Result<HashMap<i64, String>, DbErr> {
    let all = user::Entity::find().filter(user::Column::Id.is_in(ids)).all(db).await?;
    Ok(all.into_iter().map(|u| (u.id, u.email)).collect())
}

pub async fn by_email<C: ConnectionTrait>(db: &C, email: &str) -> Result<Option<user::Model>, DbErr> {
    user::Entity::find().filter(user::Column::Email.eq(email)).one(db).await
}

pub async fn all<C: ConnectionTrait>(db: &C) -> Result<Vec<user::Model>, DbErr> {
    user::Entity::find().order_by_asc(user::Column::Id).all(db).await
}

pub async fn count<C: ConnectionTrait>(db: &C) -> Result<u64, DbErr> {
    user::Entity::find().count(db).await
}

pub async fn insert<C: ConnectionTrait>(db: &C, email: &str, admin: bool) -> Result<user::Model, DbErr> {
    user::ActiveModel {
        email: Set(email.to_string()),
        admin: Set(admin),
        created_at: Set(Utc::now()),
        password_hash: Set(None),
        ..Default::default()
    }
    .insert(db)
    .await
}

pub async fn admins<C: ConnectionTrait>(db: &C) -> Result<u64, DbErr> {
    user::Entity::find().filter(user::Column::Admin.eq(true)).count(db).await
}

pub async fn set_admin<C: ConnectionTrait>(db: &C, id: i64, admin: bool) -> Result<(), DbErr> {
    user::Entity::update_many().col_expr(user::Column::Admin, admin.into()).filter(user::Column::Id.eq(id)).exec(db).await.map(|_| ())
}

/// Changes the account's address; an error if another one has it.
pub async fn set_email<C: ConnectionTrait>(db: &C, id: i64, email: &str) -> Result<(), DbErr> {
    user::Entity::update_many().col_expr(user::Column::Email, email.into()).filter(user::Column::Id.eq(id)).exec(db).await?;
    email_change::Entity::delete_by_id(id).exec(db).await.map(|_| ())
}

/// The address the account wants, in place of one it asked for before.
pub async fn ask_email<C: ConnectionTrait>(db: &C, id: i64, email: &str, hash: &str, expires_at: DateTime<Utc>) -> Result<(), DbErr> {
    let row = email_change::ActiveModel {
        user_id: Set(id),
        email: Set(email.into()),
        hash: Set(hash.into()),
        expires_at: Set(expires_at),
    };
    let replace = OnConflict::column(email_change::Column::UserId)
        .update_columns([email_change::Column::Email, email_change::Column::Hash, email_change::Column::ExpiresAt])
        .to_owned();
    email_change::Entity::insert(row).on_conflict(replace).exec_without_returning(db).await.map(|_| ())
}

pub async fn asked_email<C: ConnectionTrait>(db: &C, hash: &str) -> Result<Option<email_change::Model>, DbErr> {
    email_change::Entity::find().filter(email_change::Column::Hash.eq(hash)).one(db).await
}

/// Deletes the account and everything that signs in as it: tokens,
/// sessions, invite links, login codes and team memberships.
pub async fn delete<C: ConnectionTrait>(db: &C, id: i64) -> Result<(), DbErr> {
    crate::two_step::repo::delete(db, id).await?;
    email_change::Entity::delete_by_id(id).exec(db).await?;
    crate::sso::repo::delete_for(db, id).await?;
    token::Entity::delete_many().filter(token::Column::UserId.eq(id)).exec(db).await?;
    session::Entity::delete_many().filter(session::Column::UserId.eq(id)).exec(db).await?;
    invite::Entity::delete_many().filter(invite::Column::UserId.eq(id)).exec(db).await?;
    oauth_code::Entity::delete_many().filter(oauth_code::Column::UserId.eq(id)).exec(db).await?;
    member::Entity::delete_many().filter(member::Column::UserId.eq(id)).exec(db).await?;
    user::Entity::delete_by_id(id).exec(db).await.map(|_| ())
}
