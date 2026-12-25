use std::collections::HashSet;

use chrono::Utc;
use sea_orm::sea_query::OnConflict;
use sea_orm::{ActiveModelTrait, ColumnTrait, ConnectionTrait, DbErr, EntityTrait, PaginatorTrait, QueryFilter, Set};

use crate::entity::{recovery_code, two_step};

pub async fn get<C: ConnectionTrait>(db: &C, user_id: i64) -> Result<Option<two_step::Model>, DbErr> {
    two_step::Entity::find_by_id(user_id).one(db).await
}

/// The accounts that have it on.
pub async fn users<C: ConnectionTrait>(db: &C) -> Result<HashSet<i64>, DbErr> {
    let on = two_step::Entity::find().filter(two_step::Column::OnAt.is_not_null()).all(db).await?;
    Ok(on.into_iter().map(|t| t.user_id).collect())
}

/// A new secret, not on yet; replaces one that never was.
pub async fn start<C: ConnectionTrait>(db: &C, user_id: i64, secret: Vec<u8>) -> Result<(), DbErr> {
    let row = two_step::ActiveModel { user_id: Set(user_id), secret: Set(secret), on_at: Set(None), last_step: Set(0) };
    let replace = OnConflict::column(two_step::Column::UserId)
        .update_columns([two_step::Column::Secret, two_step::Column::OnAt, two_step::Column::LastStep])
        .to_owned();
    two_step::Entity::insert(row).on_conflict(replace).exec_without_returning(db).await.map(|_| ())
}

/// Uses the code of `step`; false if it, or a later one, was used already.
pub async fn use_step<C: ConnectionTrait>(db: &C, user_id: i64, step: i64) -> Result<bool, DbErr> {
    let r = two_step::Entity::update_many()
        .col_expr(two_step::Column::LastStep, step.into())
        .filter(two_step::Column::UserId.eq(user_id))
        .filter(two_step::Column::LastStep.lt(step))
        .exec(db)
        .await?;
    Ok(r.rows_affected == 1)
}

/// Turns it on; false if it was already.
pub async fn turn_on<C: ConnectionTrait>(db: &C, user_id: i64) -> Result<bool, DbErr> {
    let r = two_step::Entity::update_many()
        .col_expr(two_step::Column::OnAt, Utc::now().into())
        .filter(two_step::Column::UserId.eq(user_id))
        .filter(two_step::Column::OnAt.is_null())
        .exec(db)
        .await?;
    Ok(r.rows_affected == 1)
}

/// Removes the secret and the recovery codes.
pub async fn delete<C: ConnectionTrait>(db: &C, user_id: i64) -> Result<(), DbErr> {
    recovery_code::Entity::delete_many().filter(recovery_code::Column::UserId.eq(user_id)).exec(db).await?;
    two_step::Entity::delete_by_id(user_id).exec(db).await.map(|_| ())
}

pub async fn set_recovery<C: ConnectionTrait>(db: &C, user_id: i64, hashes: Vec<String>) -> Result<(), DbErr> {
    recovery_code::Entity::delete_many().filter(recovery_code::Column::UserId.eq(user_id)).exec(db).await?;
    for hash in hashes {
        recovery_code::ActiveModel { user_id: Set(user_id), hash: Set(hash), ..Default::default() }.insert(db).await?;
    }
    Ok(())
}

pub async fn recovery_left<C: ConnectionTrait>(db: &C, user_id: i64) -> Result<u64, DbErr> {
    recovery_code::Entity::find().filter(recovery_code::Column::UserId.eq(user_id)).count(db).await
}

/// Uses a recovery code; false if there's none like it.
pub async fn use_recovery<C: ConnectionTrait>(db: &C, user_id: i64, hash: &str) -> Result<bool, DbErr> {
    let theirs = recovery_code::Entity::delete_many().filter(recovery_code::Column::UserId.eq(user_id));
    Ok(theirs.filter(recovery_code::Column::Hash.eq(hash)).exec(db).await?.rows_affected == 1)
}
