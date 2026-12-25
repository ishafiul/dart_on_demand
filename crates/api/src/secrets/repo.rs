use chrono::Utc;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DbErr, EntityTrait, IntoActiveModel, PaginatorTrait, QueryFilter,
    QueryOrder, Set,
};

use crate::entity::{app, app_key, preview_var, secret};

pub async fn for_app<C: ConnectionTrait>(db: &C, app_id: i64) -> Result<Vec<secret::Model>, DbErr> {
    secret::Entity::find().filter(secret::Column::AppId.eq(app_id)).order_by_asc(secret::Column::Name).all(db).await
}

/// The variables for an app's previews.
pub async fn for_previews<C: ConnectionTrait>(db: &C, app_id: i64) -> Result<Vec<preview_var::Model>, DbErr> {
    preview_var::Entity::find().filter(preview_var::Column::AppId.eq(app_id)).order_by_asc(preview_var::Column::Name).all(db).await
}

pub async fn set_for_previews<C: ConnectionTrait>(db: &C, app_id: i64, name: &str, sealed: Vec<u8>, by: i64) -> Result<(), DbErr> {
    delete_for_previews(db, app_id, name).await?;
    let row = preview_var::ActiveModel {
        app_id: Set(app_id),
        name: Set(name.to_string()),
        sealed: Set(sealed),
        updated_at: Set(Utc::now()),
        updated_by: Set(Some(by)),
        ..Default::default()
    };
    row.insert(db).await.map(|_| ())
}

pub async fn delete_for_previews<C: ConnectionTrait>(db: &C, app_id: i64, name: &str) -> Result<bool, DbErr> {
    let of = preview_var::Entity::delete_many().filter(preview_var::Column::AppId.eq(app_id)).filter(preview_var::Column::Name.eq(name));
    Ok(of.exec(db).await?.rows_affected > 0)
}

pub async fn count<C: ConnectionTrait>(db: &C, app_id: i64) -> Result<u64, DbErr> {
    secret::Entity::find().filter(secret::Column::AppId.eq(app_id)).count(db).await
}

pub async fn upsert<C: ConnectionTrait>(db: &C, app_id: i64, name: &str, sealed: Vec<u8>, by: i64) -> Result<(), DbErr> {
    let existing =
        secret::Entity::find().filter(secret::Column::AppId.eq(app_id)).filter(secret::Column::Name.eq(name)).one(db).await?;
    match existing {
        Some(s) => {
            let mut a = s.into_active_model();
            a.sealed = Set(sealed);
            a.updated_at = Set(Utc::now());
            a.updated_by = Set(Some(by));
            a.update(db).await.map(|_| ())
        }
        None => secret::ActiveModel {
            app_id: Set(app_id),
            name: Set(name.to_string()),
            sealed: Set(sealed),
            updated_at: Set(Utc::now()),
            updated_by: Set(Some(by)),
            ..Default::default()
        }
        .insert(db)
        .await
        .map(|_| ()),
    }
}

pub async fn delete<C: ConnectionTrait>(db: &C, app_id: i64, name: &str) -> Result<bool, DbErr> {
    let r = secret::Entity::delete_many()
        .filter(secret::Column::AppId.eq(app_id))
        .filter(secret::Column::Name.eq(name))
        .exec(db)
        .await?;
    Ok(r.rows_affected > 0)
}

pub async fn key<C: ConnectionTrait>(db: &C, app_id: i64) -> Result<Option<app_key::Model>, DbErr> {
    app_key::Entity::find_by_id(app_id).one(db).await
}

pub async fn insert_key<C: ConnectionTrait>(db: &C, app_id: i64, wrapped: Vec<u8>) -> Result<(), DbErr> {
    app_key::ActiveModel { app_id: Set(app_id), wrapped: Set(wrapped), created_at: Set(Utc::now()) }
        .insert(db)
        .await
        .map(|_| ())
}

/// Bumps and returns the app's secrets revision.
pub async fn bump<C: ConnectionTrait>(db: &C, a: app::Model) -> Result<i64, DbErr> {
    let next = a.secrets_rev + 1;
    let mut m = a.into_active_model();
    m.secrets_rev = Set(next);
    m.update(db).await?;
    Ok(next)
}

/// Apps that have had secrets.
pub async fn with_secrets<C: ConnectionTrait>(db: &C) -> Result<Vec<app::Model>, DbErr> {
    app::Entity::find().filter(app::Column::SecretsRev.gt(0)).order_by_asc(app::Column::Name).all(db).await
}
