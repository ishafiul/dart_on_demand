use chrono::Utc;
use sea_orm::{ActiveModelTrait, ColumnTrait, ConnectionTrait, DbErr, EntityTrait, QueryFilter, QueryOrder, Set};

use crate::entity::{app, asset_bundle, build, lib_bundle};

pub async fn by_name<C: ConnectionTrait>(db: &C, name: &str) -> Result<Option<app::Model>, DbErr> {
    app::Entity::find().filter(app::Column::Name.eq(name)).one(db).await
}

/// The app these teams call `label`, if one of them has one.
pub async fn by_label<C: ConnectionTrait>(db: &C, teams: Vec<i64>, label: &str) -> Result<Vec<app::Model>, DbErr> {
    app::Entity::find().filter(app::Column::TeamId.is_in(teams)).filter(app::Column::Label.eq(label)).all(db).await
}

/// A new app: its id `name`, and what the team calls it.
pub async fn insert<C: ConnectionTrait>(db: &C, name: &str, label: &str, team_id: i64) -> Result<app::Model, DbErr> {
    app::ActiveModel {
        name: Set(name.to_string()),
        label: Set(label.to_string()),
        team_id: Set(team_id),
        created_at: Set(Utc::now()),
        secrets_rev: Set(0),
        ..Default::default()
    }
    .insert(db)
    .await
}

/// Apps of these teams (every app if None), by name.
/// The apps of these teams, by name.
pub async fn list<C: ConnectionTrait>(db: &C, teams: Vec<i64>) -> Result<Vec<app::Model>, DbErr> {
    app::Entity::find().filter(app::Column::TeamId.is_in(teams)).order_by_asc(app::Column::Name).all(db).await
}

pub async fn build<C: ConnectionTrait>(db: &C, team_id: i64, sha: &str) -> Result<Option<build::Model>, DbErr> {
    build::Entity::find().filter(build::Column::TeamId.eq(team_id)).filter(build::Column::Sha256.eq(sha)).one(db).await
}

pub async fn insert_build<C: ConnectionTrait>(
    db: &C,
    team_id: i64,
    sha: &str,
    size: u64,
    dart: &str,
    target: &str,
) -> Result<build::Model, DbErr> {
    build::ActiveModel {
        team_id: Set(team_id),
        sha256: Set(sha.to_string()),
        size: Set(size as i64),
        dart: Set(dart.to_string()),
        target: Set(target.to_string()),
        created_at: Set(Utc::now()),
        ..Default::default()
    }
    .insert(db)
    .await
}

pub async fn assets<C: ConnectionTrait>(db: &C, team_id: i64, sha: &str) -> Result<Option<asset_bundle::Model>, DbErr> {
    asset_bundle::Entity::find()
        .filter(asset_bundle::Column::TeamId.eq(team_id))
        .filter(asset_bundle::Column::Sha256.eq(sha))
        .one(db)
        .await
}

pub async fn insert_assets<C: ConnectionTrait>(
    db: &C,
    team_id: i64,
    sha: &str,
    size: u64,
    files: usize,
) -> Result<asset_bundle::Model, DbErr> {
    asset_bundle::ActiveModel {
        team_id: Set(team_id),
        sha256: Set(sha.to_string()),
        size: Set(size as i64),
        files: Set(files as i64),
        created_at: Set(Utc::now()),
        ..Default::default()
    }
    .insert(db)
    .await
}

pub async fn libs<C: ConnectionTrait>(db: &C, team_id: i64, sha: &str) -> Result<Option<lib_bundle::Model>, DbErr> {
    lib_bundle::Entity::find()
        .filter(lib_bundle::Column::TeamId.eq(team_id))
        .filter(lib_bundle::Column::Sha256.eq(sha))
        .one(db)
        .await
}

pub async fn insert_libs<C: ConnectionTrait>(
    db: &C,
    team_id: i64,
    sha: &str,
    size: u64,
    files: usize,
) -> Result<lib_bundle::Model, DbErr> {
    lib_bundle::ActiveModel {
        team_id: Set(team_id),
        sha256: Set(sha.to_string()),
        size: Set(size as i64),
        files: Set(files as i64),
        created_at: Set(Utc::now()),
        ..Default::default()
    }
    .insert(db)
    .await
}
