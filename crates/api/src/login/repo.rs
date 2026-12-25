use chrono::{DateTime, Utc};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DbErr, EntityTrait, ExprTrait, IntoActiveModel, QueryFilter, QueryOrder, Set,
};

use super::session::Browser;
use crate::entity::{invite, oauth_code, session, user};

pub async fn insert_session<C: ConnectionTrait>(
    db: &C,
    user_id: i64,
    hash: &str,
    csrf: &str,
    expires_at: DateTime<Utc>,
    browser: &Browser,
) -> Result<(), DbErr> {
    session::ActiveModel {
        user_id: Set(user_id),
        hash: Set(hash.into()),
        csrf: Set(csrf.into()),
        created_at: Set(Utc::now()),
        expires_at: Set(expires_at),
        ip: Set(browser.ip.map(|ip| ip.to_canonical().to_string())),
        agent: Set(browser.agent.clone()),
        seen_at: Set(None),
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

/// The user's sessions that haven't ended, newest first.
pub async fn sessions<C: ConnectionTrait>(db: &C, user_id: i64) -> Result<Vec<session::Model>, DbErr> {
    let theirs = session::Entity::find().filter(session::Column::UserId.eq(user_id));
    theirs.filter(session::Column::ExpiresAt.gt(Utc::now())).order_by_desc(session::Column::Id).all(db).await
}

pub async fn seen<C: ConnectionTrait>(db: &C, id: i64, at: DateTime<Utc>) -> Result<(), DbErr> {
    let one = session::Entity::update_many().filter(session::Column::Id.eq(id));
    one.col_expr(session::Column::SeenAt, at.into()).exec(db).await.map(|_| ())
}

/// Ends one of the user's sessions; false if they have none with that id.
pub async fn delete_session_of<C: ConnectionTrait>(db: &C, user_id: i64, id: i64) -> Result<bool, DbErr> {
    let theirs = session::Entity::delete_many().filter(session::Column::UserId.eq(user_id));
    Ok(theirs.filter(session::Column::Id.eq(id)).exec(db).await?.rows_affected > 0)
}

/// Ends the user's sessions but `keep`; returns how many.
pub async fn delete_other_sessions<C: ConnectionTrait>(db: &C, user_id: i64, keep: Option<i64>) -> Result<u64, DbErr> {
    let theirs = session::Entity::delete_many().filter(session::Column::UserId.eq(user_id));
    Ok(theirs.filter(session::Column::Id.ne(keep.unwrap_or(0))).exec(db).await?.rows_affected)
}

pub async fn insert_invite<C: ConnectionTrait>(
    db: &C,
    user_id: i64,
    hash: &str,
    expires_at: DateTime<Utc>,
    created_by: Option<i64>,
) -> Result<(), DbErr> {
    invite::ActiveModel {
        user_id: Set(user_id),
        hash: Set(hash.into()),
        created_at: Set(Utc::now()),
        expires_at: Set(expires_at),
        used_at: Set(None),
        created_by: Set(created_by),
        ..Default::default()
    }
    .insert(db)
    .await
    .map(|_| ())
}

pub async fn invite<C: ConnectionTrait>(db: &C, hash: &str) -> Result<Option<invite::Model>, DbErr> {
    invite::Entity::find().filter(invite::Column::Hash.eq(hash)).one(db).await
}

/// Deletes the unused links `admin` made for others, and those from before
/// it was kept who made them.
pub async fn delete_invites_by<C: ConnectionTrait>(db: &C, admin: i64) -> Result<(), DbErr> {
    let theirs = invite::Column::CreatedBy.eq(admin).or(invite::Column::CreatedBy.is_null());
    invite::Entity::delete_many().filter(invite::Column::UsedAt.is_null()).filter(theirs).exec(db).await.map(|_| ())
}

/// Deletes the user's unused password links.
pub async fn delete_invites_for<C: ConnectionTrait>(db: &C, user_id: i64) -> Result<(), DbErr> {
    let theirs = invite::Entity::delete_many().filter(invite::Column::UserId.eq(user_id));
    theirs.filter(invite::Column::UsedAt.is_null()).exec(db).await.map(|_| ())
}

/// Marks an invite used; false if it already was.
pub async fn use_invite<C: ConnectionTrait>(db: &C, id: i64) -> Result<bool, DbErr> {
    let r = invite::Entity::update_many()
        .col_expr(invite::Column::UsedAt, Utc::now().into())
        .filter(invite::Column::Id.eq(id))
        .filter(invite::Column::UsedAt.is_null())
        .exec(db)
        .await?;
    Ok(r.rows_affected == 1)
}

/// Ends the user's ways in that a password gave: sessions (except the one
/// with hash `keep`), unused password links and unused `dod login` codes.
pub async fn end_access<C: ConnectionTrait>(db: &C, user_id: i64, keep: Option<&str>) -> Result<(), DbErr> {
    let sessions = session::Entity::delete_many().filter(session::Column::UserId.eq(user_id));
    sessions.filter(session::Column::Hash.ne(keep.unwrap_or_default())).exec(db).await?;
    delete_invites_for(db, user_id).await?;
    let codes = oauth_code::Entity::delete_many().filter(oauth_code::Column::UserId.eq(user_id));
    codes.filter(oauth_code::Column::UsedAt.is_null()).exec(db).await?;
    Ok(())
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
