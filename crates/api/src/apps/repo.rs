use chrono::{DateTime, Utc};
use sea_orm::sea_query::OnConflict;
use sea_orm::{ActiveModelTrait, ColumnTrait, ConnectionTrait, DbErr, EntityTrait, QueryFilter, QueryOrder, Set, Unchanged};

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
        shared_data: Set(false),
        ..Default::default()
    }
    .insert(db)
    .await
}

/// A new preview of `of`, in its team.
pub async fn insert_preview<C: ConnectionTrait>(db: &C, name: &str, label: &str, of: &app::Model, preview: &str) -> Result<app::Model, DbErr> {
    let a = insert(db, name, label, of.team_id).await?;
    let a = app::ActiveModel { id: Unchanged(a.id), preview_of: Set(Some(of.id)), preview_name: Set(Some(preview.to_string())), ..Default::default() };
    a.update(db).await
}

/// How long a preview stays, and whose data it uses.
pub async fn keep_preview<C: ConnectionTrait>(db: &C, id: i64, until: DateTime<Utc>, shared_data: bool) -> Result<app::Model, DbErr> {
    let a = app::ActiveModel { id: Unchanged(id), expires_at: Set(Some(until)), shared_data: Set(shared_data), ..Default::default() };
    a.update(db).await
}

/// An app's previews, by name.
pub async fn previews<C: ConnectionTrait>(db: &C, of: i64) -> Result<Vec<app::Model>, DbErr> {
    app::Entity::find().filter(app::Column::PreviewOf.eq(of)).order_by_asc(app::Column::PreviewName).all(db).await
}

/// Previews whose time is over.
pub async fn over<C: ConnectionTrait>(db: &C, now: DateTime<Utc>) -> Result<Vec<app::Model>, DbErr> {
    app::Entity::find().filter(app::Column::PreviewOf.is_not_null()).filter(app::Column::ExpiresAt.lt(now)).all(db).await
}

pub async fn by_id<C: ConnectionTrait>(db: &C, id: i64) -> Result<Option<app::Model>, DbErr> {
    app::Entity::find_by_id(id).one(db).await
}

pub async fn delete<C: ConnectionTrait>(db: &C, id: i64) -> Result<(), DbErr> {
    app::Entity::delete_by_id(id).exec(db).await.map(|_| ())
}

/// Its new team, and what that calls it.
pub async fn change<C: ConnectionTrait>(db: &C, id: i64, label: &str, team_id: i64) -> Result<(), DbErr> {
    let a = app::ActiveModel { id: Unchanged(id), label: Set(label.to_string()), team_id: Set(team_id), ..Default::default() };
    a.update(db).await.map(|_| ())
}

/// The apps of these teams, by name.
pub async fn list<C: ConnectionTrait>(db: &C, teams: Vec<i64>) -> Result<Vec<app::Model>, DbErr> {
    app::Entity::find().filter(app::Column::TeamId.is_in(teams)).order_by_asc(app::Column::Name).all(db).await
}

pub async fn build<C: ConnectionTrait>(db: &C, team_id: i64, sha: &str) -> Result<Option<build::Model>, DbErr> {
    build::Entity::find().filter(build::Column::TeamId.eq(team_id)).filter(build::Column::Sha256.eq(sha)).one(db).await
}

/// Saves an upload, with whether it is new: another one of the same content may
/// have been faster.
pub async fn insert_build<C: ConnectionTrait>(
    db: &C,
    team_id: i64,
    sha: &str,
    size: u64,
    dart: &str,
    target: &str,
) -> Result<(build::Model, bool), DbErr> {
    let row = build::ActiveModel {
        team_id: Set(team_id),
        sha256: Set(sha.to_string()),
        size: Set(size as i64),
        dart: Set(dart.to_string()),
        target: Set(target.to_string()),
        created_at: Set(Utc::now()),
        ..Default::default()
    };
    let once = OnConflict::columns([build::Column::TeamId, build::Column::Sha256]).do_nothing().to_owned();
    let new = build::Entity::insert(row).on_conflict(once).exec_without_returning(db).await? > 0;
    let row = build(db, team_id, sha).await?.ok_or_else(|| DbErr::RecordNotFound(sha.to_string()))?;
    Ok((row, new))
}

pub async fn assets<C: ConnectionTrait>(db: &C, team_id: i64, sha: &str) -> Result<Option<asset_bundle::Model>, DbErr> {
    asset_bundle::Entity::find()
        .filter(asset_bundle::Column::TeamId.eq(team_id))
        .filter(asset_bundle::Column::Sha256.eq(sha))
        .one(db)
        .await
}

/// Saves an upload, with whether it is new: another one of the same content may
/// have been faster.
pub async fn insert_assets<C: ConnectionTrait>(
    db: &C,
    team_id: i64,
    sha: &str,
    size: u64,
    files: usize,
) -> Result<(asset_bundle::Model, bool), DbErr> {
    let row = asset_bundle::ActiveModel {
        team_id: Set(team_id),
        sha256: Set(sha.to_string()),
        size: Set(size as i64),
        files: Set(files as i64),
        created_at: Set(Utc::now()),
        ..Default::default()
    };
    let once = OnConflict::columns([asset_bundle::Column::TeamId, asset_bundle::Column::Sha256]).do_nothing().to_owned();
    let new = asset_bundle::Entity::insert(row).on_conflict(once).exec_without_returning(db).await? > 0;
    let row = assets(db, team_id, sha).await?.ok_or_else(|| DbErr::RecordNotFound(sha.to_string()))?;
    Ok((row, new))
}

pub async fn libs<C: ConnectionTrait>(db: &C, team_id: i64, sha: &str) -> Result<Option<lib_bundle::Model>, DbErr> {
    lib_bundle::Entity::find()
        .filter(lib_bundle::Column::TeamId.eq(team_id))
        .filter(lib_bundle::Column::Sha256.eq(sha))
        .one(db)
        .await
}

/// Saves an upload, with whether it is new: another one of the same content may
/// have been faster.
pub async fn insert_libs<C: ConnectionTrait>(
    db: &C,
    team_id: i64,
    sha: &str,
    size: u64,
    files: usize,
) -> Result<(lib_bundle::Model, bool), DbErr> {
    let row = lib_bundle::ActiveModel {
        team_id: Set(team_id),
        sha256: Set(sha.to_string()),
        size: Set(size as i64),
        files: Set(files as i64),
        created_at: Set(Utc::now()),
        ..Default::default()
    };
    let once = OnConflict::columns([lib_bundle::Column::TeamId, lib_bundle::Column::Sha256]).do_nothing().to_owned();
    let new = lib_bundle::Entity::insert(row).on_conflict(once).exec_without_returning(db).await? > 0;
    let row = libs(db, team_id, sha).await?.ok_or_else(|| DbErr::RecordNotFound(sha.to_string()))?;
    Ok((row, new))
}
