use chrono::Utc;
use sea_orm::{ActiveModelTrait, ColumnTrait, ConnectionTrait, DbErr, EntityTrait, QueryFilter, QueryOrder, Set};

use crate::entity::{app, build};

pub async fn by_name<C: ConnectionTrait>(db: &C, name: &str) -> Result<Option<app::Model>, DbErr> {
    app::Entity::find().filter(app::Column::Name.eq(name)).one(db).await
}

pub async fn insert<C: ConnectionTrait>(db: &C, name: &str, team_id: i64) -> Result<app::Model, DbErr> {
    app::ActiveModel {
        name: Set(name.to_string()),
        team_id: Set(team_id),
        created_at: Set(Utc::now()),
        secrets_rev: Set(0),
        ..Default::default()
    }
    .insert(db)
    .await
}

/// Apps of these teams (every app if None), by name.
pub async fn list<C: ConnectionTrait>(db: &C, teams: Option<Vec<i64>>) -> Result<Vec<app::Model>, DbErr> {
    let mut q = app::Entity::find().order_by_asc(app::Column::Name);
    if let Some(ids) = teams {
        q = q.filter(app::Column::TeamId.is_in(ids));
    }
    q.all(db).await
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
