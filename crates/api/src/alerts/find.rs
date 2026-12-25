//! What is wrong now.

use std::collections::HashMap;

use chrono::{DateTime, Duration, Utc};
use sea_orm::sea_query::{Expr, ExprTrait};
use sea_orm::{ColumnTrait, EntityTrait, FromQueryResult, QueryFilter, QuerySelect};

use super::model::AlertKind;
use super::service::Certificates;
use crate::entity::{app, app_minute, node};
use crate::error::ApiResult;
use crate::state::AppState;

/// A node that didn't report for this long is offline. An update restarts it
/// in less.
const OFFLINE: Duration = Duration::minutes(3);
/// Many errors: at least this many of these minutes' requests, and a tenth of
/// them.
const ERROR_MINUTES: i64 = 5;
const ERRORS: i64 = 20;

/// One thing that is wrong now.
#[derive(Debug, PartialEq)]
pub struct Problem {
    /// The same each time it is found: `crash:shop-k3f9x2`.
    pub id: String,
    pub team_id: Option<i64>,
    pub kind: AlertKind,
    pub app: Option<String>,
    pub title: String,
    pub detail: String,
}

#[derive(FromQueryResult)]
struct Answers {
    app: String,
    requests: i64,
    errors: i64,
}

pub async fn problems(s: &AppState, certificates: &Certificates, now: DateTime<Utc>) -> ApiResult<Vec<Problem>> {
    let mut out = Vec::new();
    for n in node::Entity::find().all(&s.db).await? {
        // Its token is remembered as used only now and then, its reports are not.
        let last = Ord::max(n.last_seen_at, s.live.node(&n.name).map(|l| l.reported_at));
        // One that never reported is still being set up.
        if let Some(last) = last.filter(|at| now - *at > OFFLINE) {
            out.push(Problem {
                id: format!("node:{}", n.id),
                team_id: None,
                kind: AlertKind::Node,
                app: None,
                title: format!("The node {} is offline", n.name),
                detail: format!("It last reported at {}. Apps don't answer there until it's back.", last.format("%Y-%m-%d %H:%M UTC")),
            });
        }
    }

    // Not previews: people try things there.
    let apps = app::Entity::find().filter(app::Column::PreviewOf.is_null()).all(&s.db).await?;
    let mut of_app = |a: &app::Model, kind: AlertKind, what: &str, title: String, detail: String| {
        out.push(Problem { id: format!("{what}:{}", a.name), team_id: Some(a.team_id), kind, app: Some(a.name.clone()), title, detail })
    };
    let errors = many_errors(s, &apps, now).await?;
    let (kv, queue) = (s.live.kv_write_limit().flatten(), s.live.queue_limit().flatten());
    for a in &apps {
        let crashing = s.live.summary(&a.name).crashing;
        if let Some(c) = &crashing {
            let detail = format!("It crashed or didn't start {} times in a row, the last time: {}. It waits longer before each new start.", c.in_a_row, c.why);
            of_app(a, AlertKind::Crash, "crash", format!("{} keeps crashing", a.label), detail);
        }
        // They would be about the same thing.
        if let Some(e) = errors.get(a.name.as_str()).filter(|_| crashing.is_none()) {
            let detail = format!("{} of {} requests in the last {ERROR_MINUTES} minutes were answered with an error (5xx).", e.errors, e.requests);
            of_app(a, AlertKind::Errors, "errors", format!("{} answers many requests with an error", a.label), detail);
        }
        if let Some(max) = kv.filter(|max| s.live.kv_writes(&a.name).is_some_and(|n| n >= *max)) {
            let detail = format!("It made its {max} KV writes for this month (UTC). It can still read, and write again next month.");
            of_app(a, AlertKind::Limit, "kv", format!("{} can't write to its stores", a.label), detail);
        }
        if let Some(max) = queue.filter(|max| s.live.queue_sent(&a.name).is_some_and(|n| n >= *max)) {
            let detail = format!("It sent its {max} queue messages for this month (UTC). Those already sent are still handled; it can send again next month.");
            of_app(a, AlertKind::Limit, "queue", format!("{} can't send queue messages", a.label), detail);
        }
    }

    for (team, which, detail) in s.quotas.reached().await? {
        out.push(Problem {
            id: format!("quota-{which}:{team}"),
            team_id: Some(team),
            kind: AlertKind::Limit,
            app: None,
            title: "A team quota is used up".into(),
            detail: format!("{detail} An admin can raise it."),
        });
    }

    for (domain, app_id, error) in certificates.failing() {
        let a = match app_id {
            Some(id) => match apps.iter().find(|a| a.id == id) {
                Some(a) => Some(a),
                None => continue,
            },
            None => None,
        };
        let help = "Check that its DNS records still lead to this server.";
        out.push(Problem {
            id: format!("https:{domain}"),
            team_id: a.map(|a| a.team_id),
            kind: AlertKind::Https,
            app: a.map(|a| a.name.clone()),
            title: format!("HTTPS for {domain} has a problem"),
            detail: format!("{error} {help}"),
        });
    }

    if let Some(detail) = s.backups.trouble().await? {
        out.push(Problem { id: "backup".into(), team_id: None, kind: AlertKind::Backup, app: None, title: "The server has no fresh backup".into(), detail });
    }
    Ok(out)
}

/// Apps that answered many requests with an error lately.
async fn many_errors(s: &AppState, apps: &[app::Model], now: DateTime<Utc>) -> ApiResult<HashMap<String, Answers>> {
    use app_minute::Column::*;
    // The minute that runs now isn't reported yet.
    let since = now.timestamp().div_euclid(60) * 60 - ERROR_MINUTES * 60;
    let sums: Vec<Answers> = app_minute::Entity::find()
        .select_only()
        .column(App)
        .column_as(Requests.sum(), "requests")
        .column_as(S5xx.sum(), "errors")
        .filter(App.is_in(apps.iter().map(|a| a.name.as_str())))
        .filter(Minute.gte(since))
        .group_by(App)
        .having(Expr::expr(S5xx.sum()).gte(ERRORS))
        .into_model()
        .all(&s.db)
        .await?;
    Ok(sums.into_iter().filter(|a| a.errors * 10 >= a.requests).map(|a| (a.app.clone(), a)).collect())
}
