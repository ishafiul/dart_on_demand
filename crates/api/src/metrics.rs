//! `GET /metrics` for Prometheus: the service itself, and which nodes it
//! hears from. How apps do is on each node (`RUNTIME_METRICS_LISTEN`).
//!
//! Everyone reaches the service, so there is nothing here without a token
//! (`API_METRICS_TOKEN`): it opens only this.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use chrono::Utc;
use sea_orm::{ColumnTrait, EntityTrait, PaginatorTrait, QueryFilter};
use store::metrics::{allowed, Page, CONTENT_TYPE};

use crate::alerts::model::AlertKind;
use crate::entity::{alert, app, node, team, user};
use crate::error::ApiResult;
use crate::state::AppState;

/// Answers of this service, by class of status: 1xx to 5xx.
#[derive(Clone, Default)]
pub struct Answers(Arc<[AtomicU64; 5]>);

impl Answers {
    pub async fn count(self, req: Request, next: Next) -> Response {
        let r = next.run(req).await;
        self.0[usize::from(r.status().as_u16() / 100).clamp(1, 5) - 1].fetch_add(1, Ordering::Relaxed);
        r
    }
}

pub async fn metrics(State(s): State<AppState>, headers: HeaderMap) -> Response {
    let Some(token) = &s.metrics_token else {
        return (StatusCode::NOT_FOUND, "set API_METRICS_TOKEN to turn this on\n").into_response();
    };
    if !allowed(headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()), token) {
        return (StatusCode::UNAUTHORIZED, "needs Authorization: Bearer <API_METRICS_TOKEN>\n").into_response();
    }
    match page(&s).await {
        Ok(text) => ([(header::CONTENT_TYPE, CONTENT_TYPE)], text).into_response(),
        Err(e) => e.into_response(),
    }
}

async fn page(s: &AppState) -> ApiResult<String> {
    let mut p = Page::default();
    p.metric("dod_api_info", "gauge", "The deploy service's version.").sample(&[("version", store::VERSION)], 1);
    p.metric("dod_api_requests_total", "counter", "Requests the deploy service answered, by class of status.");
    for (class, n) in ["1xx", "2xx", "3xx", "4xx", "5xx"].iter().zip(s.answers.0.iter()) {
        p.sample(&[("status", class)], n.load(Ordering::Relaxed));
    }
    p.one("dod_apps", "gauge", "Apps, also those that are offline.", app::Entity::find().count(&s.db).await?);
    p.one("dod_teams", "gauge", "Teams.", team::Entity::find().count(&s.db).await?);
    p.one("dod_users", "gauge", "Accounts.", user::Entity::find().count(&s.db).await?);

    let nodes = node::Entity::find().all(&s.db).await?;
    let live: Vec<_> = nodes.iter().map(|n| (n, s.live.node(&n.name))).collect();
    p.metric("dod_fleet_node_up", "gauge", "1 while the node reports.");
    for (n, l) in &live {
        p.sample(&[("node", &n.name)], u8::from(l.as_ref().is_some_and(|l| l.online)));
    }
    p.metric("dod_fleet_node_last_report_timestamp_seconds", "gauge", "When the node last reported.");
    for (n, l) in &live {
        if let Some(at) = Ord::max(n.last_seen_at, l.as_ref().map(|l| l.reported_at)) {
            p.sample(&[("node", &n.name)], at.timestamp());
        }
    }
    p.metric("dod_fleet_node_paused", "gauge", "1 while an admin paused it.");
    for (n, _) in &live {
        p.sample(&[("node", &n.name)], u8::from(n.paused));
    }

    let open = alert::Entity::find().filter(alert::Column::EndedAt.is_null()).all(&s.db).await?;
    p.metric("dod_alerts", "gauge", "Problems the deploy service sees now, by kind.");
    for kind in AlertKind::ALL {
        p.sample(&[("kind", kind.as_str())], open.iter().filter(|a| a.kind == kind.as_str()).count());
    }
    if let Some(at) = s.backups.last_at().await? {
        p.one("dod_backup_age_seconds", "gauge", "Since the last backup that worked.", (Utc::now() - at).num_seconds().max(0));
    }
    Ok(p.text())
}
