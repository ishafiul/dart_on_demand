use chrono::Utc;
use sea_orm::{ActiveModelTrait, ColumnTrait, ConnectionTrait, DbErr, EntityTrait, QueryFilter, Set};

use crate::entity::identity;

pub async fn find<C: ConnectionTrait>(db: &C, issuer: &str, subject: &str) -> Result<Option<identity::Model>, DbErr> {
    identity::Entity::find()
        .filter(identity::Column::Issuer.eq(issuer))
        .filter(identity::Column::Subject.eq(subject))
        .one(db)
        .await
}

pub async fn of_user<C: ConnectionTrait>(db: &C, user_id: i64) -> Result<Vec<identity::Model>, DbErr> {
    identity::Entity::find().filter(identity::Column::UserId.eq(user_id)).all(db).await
}

pub async fn all<C: ConnectionTrait>(db: &C) -> Result<Vec<identity::Model>, DbErr> {
    identity::Entity::find().all(db).await
}

pub async fn insert<C: ConnectionTrait>(db: &C, user_id: i64, issuer: &str, subject: &str, label: &str) -> Result<(), DbErr> {
    identity::ActiveModel {
        user_id: Set(user_id),
        issuer: Set(issuer.into()),
        subject: Set(subject.into()),
        label: Set(label.into()),
        created_at: Set(Utc::now()),
        ..Default::default()
    }
    .insert(db)
    .await
    .map(|_| ())
}

pub async fn delete<C: ConnectionTrait>(db: &C, id: i64) -> Result<(), DbErr> {
    identity::Entity::delete_by_id(id).exec(db).await.map(|_| ())
}

pub async fn delete_for<C: ConnectionTrait>(db: &C, user_id: i64) -> Result<(), DbErr> {
    identity::Entity::delete_many().filter(identity::Column::UserId.eq(user_id)).exec(db).await.map(|_| ())
}
