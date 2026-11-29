//! The audit log: every change is recorded with who made it.

use chrono::Utc;
use sea_orm::{ActiveModelTrait, ColumnTrait, ConnectionTrait, DbErr, EntityTrait, QueryFilter, QueryOrder, QuerySelect, Set};

use crate::entity::event;

pub struct Event<'a> {
    pub user_id: Option<i64>,
    pub team_id: Option<i64>,
    pub app: Option<&'a str>,
    pub action: &'a str,
    pub detail: String,
}

pub async fn record<C: ConnectionTrait>(db: &C, e: Event<'_>) -> Result<(), DbErr> {
    event::ActiveModel {
        at: Set(Utc::now()),
        user_id: Set(e.user_id),
        team_id: Set(e.team_id),
        app: Set(e.app.map(str::to_string)),
        action: Set(e.action.to_string()),
        detail: Set(e.detail),
        ..Default::default()
    }
    .insert(db)
    .await
    .map(|_| ())
}

/// Newest first.
pub async fn for_app<C: ConnectionTrait>(db: &C, app: &str, limit: u64) -> Result<Vec<event::Model>, DbErr> {
    event::Entity::find()
        .filter(event::Column::App.eq(app))
        .order_by_desc(event::Column::Id)
        .limit(limit)
        .all(db)
        .await
}
