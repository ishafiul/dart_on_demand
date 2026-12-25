use chrono::Utc;
use sea_orm::{ActiveModelTrait, ColumnTrait, ConnectionTrait, DbErr, EntityTrait, PaginatorTrait, QueryFilter, QueryOrder, Set};

use crate::entity::{invite, member, oauth_code, session, token, user};

pub async fn by_id<C: ConnectionTrait>(db: &C, id: i64) -> Result<Option<user::Model>, DbErr> {
    user::Entity::find_by_id(id).one(db).await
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

/// Deletes the account and everything that signs in as it: tokens,
/// sessions, invite links, login codes and team memberships.
pub async fn delete<C: ConnectionTrait>(db: &C, id: i64) -> Result<(), DbErr> {
    crate::two_step::repo::delete(db, id).await?;
    token::Entity::delete_many().filter(token::Column::UserId.eq(id)).exec(db).await?;
    session::Entity::delete_many().filter(session::Column::UserId.eq(id)).exec(db).await?;
    invite::Entity::delete_many().filter(invite::Column::UserId.eq(id)).exec(db).await?;
    oauth_code::Entity::delete_many().filter(oauth_code::Column::UserId.eq(id)).exec(db).await?;
    member::Entity::delete_many().filter(member::Column::UserId.eq(id)).exec(db).await?;
    user::Entity::delete_by_id(id).exec(db).await.map(|_| ())
}
