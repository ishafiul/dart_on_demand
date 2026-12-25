//! The audit log: every change is recorded with who made it.

mod handlers;
pub mod model;

use std::collections::HashMap;

use chrono::Utc;
use sea_orm::{ActiveModelTrait, ColumnTrait, Condition, ConnectionTrait, DbErr, EntityTrait, QueryFilter, QueryOrder, QuerySelect, Set};

use crate::entity::{event, team, user};
pub use handlers::router;
use model::{AuditEntry, AuditQuery};

/// Entries in one page of the log.
const PAGE: u64 = 100;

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

/// The last entry's id.
pub async fn last_id<C: ConnectionTrait>(db: &C) -> Result<Option<i64>, DbErr> {
    Ok(event::Entity::find().order_by_desc(event::Column::Id).one(db).await?.map(|e| e.id))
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

/// A page of the server's log, or of one team's: newest first.
async fn page<C: ConnectionTrait>(db: &C, team_id: Option<i64>, q: AuditQuery) -> Result<Vec<AuditEntry>, DbErr> {
    let mut find = event::Entity::find().order_by_desc(event::Column::Id).limit(PAGE);
    if let Some(id) = team_id {
        find = find.filter(event::Column::TeamId.eq(id));
    }
    if let Some(id) = q.before {
        find = find.filter(event::Column::Id.lt(id));
    }
    if let Some(about) = q.about {
        let (actions, starts) = about.actions();
        let any = Condition::any().add(event::Column::Action.is_in(actions.iter().copied()));
        find = find.filter(starts.iter().fold(any, |any, s| any.add(event::Column::Action.starts_with(*s))));
    }
    if let Some(email) = q.by.map(|e| e.trim().to_lowercase()).filter(|e| !e.is_empty()) {
        let Some(u) = crate::users::repo::by_email(db, &email).await? else { return Ok(Vec::new()) };
        find = find.filter(event::Column::UserId.eq(u.id));
    }
    let events = find.all(db).await?;

    let users = user::Entity::find().filter(user::Column::Id.is_in(events.iter().filter_map(|e| e.user_id))).all(db).await?;
    let users: HashMap<i64, String> = users.into_iter().map(|u| (u.id, u.email)).collect();
    let teams = team::Entity::find().filter(team::Column::Id.is_in(events.iter().filter_map(|e| e.team_id))).all(db).await?;
    let teams: HashMap<i64, String> = teams.into_iter().map(|t| (t.id, t.name)).collect();
    let entry = |e: event::Model| {
        let by = e.user_id.and_then(|id| users.get(&id).cloned());
        AuditEntry {
            id: e.id,
            at: e.at,
            action: e.action,
            detail: e.detail,
            by_deleted: e.user_id.is_some() && by.is_none(),
            by,
            team: e.team_id.and_then(|id| teams.get(&id).cloned()),
            app: e.app,
        }
    };
    Ok(events.into_iter().map(entry).collect())
}
