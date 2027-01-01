use std::convert::Infallible;
use std::time::Duration;

use axum::extract::{DefaultBodyLimit, FromRequestParts, Path, Query, State};
use axum::http::request::Parts;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::Json;
use futures_util::stream::{self, Stream};
use serde::Deserialize;
use tokio::sync::broadcast::error::RecvError;
use tokio::time::{interval_at, Instant, MissedTickBehavior};
use utoipa::IntoParams;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::model::{AppLive, AppStats, LogPage, NodeReport, OutputPage, Platform, ReportAnswer};
use super::output::OutputQuery;
use super::service::LogQuery;
use crate::auth::scope::Scope;
use crate::auth::{AuthNode, AuthUser};
use crate::changes::Changes;
use crate::error::{ApiResult, ErrorBody};
use crate::login::throttle::ClientIp;
use crate::state::AppState;

/// Largest report taken. Nodes send at most about 2 MB; older ones put
/// everything that waits in one.
const MAX_REPORT: usize = 32 << 20;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(report))
        .layer(DefaultBodyLimit::max(MAX_REPORT))
        .routes(routes!(platform))
        .routes(routes!(changes))
        .routes(routes!(app_live))
        .routes(routes!(app_stats))
        .routes(routes!(app_logs))
        .routes(routes!(app_log_history))
        .routes(routes!(app_output))
}

/// For nodes (node token): what the node sees now, sent every few seconds.
/// The answer names the apps whose live logs someone is watching.
#[utoipa::path(post, path = "/node/report", tag = "nodes", security(("node_token" = [])), request_body = NodeReport,
    responses((status = 200, description = "Kept", body = ReportAnswer), (status = 401, description = "Not a node token", body = ErrorBody)))]
async fn report(node: AuthNode, ClientIp(from): ClientIp, State(s): State<AppState>, Json(r): Json<NodeReport>) -> ApiResult<Json<ReportAnswer>> {
    let apps_url = s.site.app_url().map(|u| u.pattern());
    let update = s.updates.instruction(&node.node, &r.version, r.can_update).await?;
    if let Some(l) = &r.link {
        s.nodes.linked(&node.node, l, from, s.domains.public_ip().as_deref()).await?;
    }
    let apps = r.apps.iter().map(|a| a.name.clone()).collect();
    let watch = s.live.ingest(&node.node.name, r).await?;
    let held = s.quotas.held(s.live.usage(apps)).await?;
    Ok(Json(ReportAnswer {
        watch,
        full: held.full,
        no_writes: held.no_writes,
        paused: node.node.paused,
        apps_url,
        api_url: s.site.secure().then(|| s.site.public_url()),
        env_key: s.secrets.env_key().await?.id(),
        update_id: update.as_ref().map(|(_, id)| id.clone()),
        update_to: update.map(|(v, _)| v),
    }))
}

/// What builds must be made for: the platform (`linux-x64`) and Dart
/// version of the nodes that reported in the last 10 minutes. `dod deploy`
/// builds for it, so a Mac can deploy to Linux nodes.
#[utoipa::path(get, path = "/platform", tag = "nodes", security(("token" = [])),
    responses((status = 200, description = "OK", body = Platform), (status = 401, description = "Not signed in", body = ErrorBody)))]
async fn platform(_me: AuthUser, State(s): State<AppState>) -> Json<Platform> {
    Json(s.live.platform())
}

#[derive(Deserialize, IntoParams)]
struct After {
    /// The `epoch` of your last answer; none on the first call.
    epoch: Option<String>,
    /// The `seq` of your last answer; none on the first call.
    after: Option<u64>,
    /// Seconds to wait for a change (default 25, at most 50).
    wait: Option<u64>,
}

/// For nodes (node token): which apps' live version or env changed since
/// `after`. Waits up to `wait` seconds for one, so a node hears about a
/// deploy at once without re-reading the bucket. `full` means re-read the
/// whole bucket.
#[utoipa::path(get, path = "/node/changes", tag = "nodes", security(("node_token" = [])), params(After),
    responses((status = 200, description = "OK", body = Changes), (status = 401, description = "Not a node token", body = ErrorBody)))]
async fn changes(_node: AuthNode, State(s): State<AppState>, Query(q): Query<After>) -> Json<Changes> {
    let wait = Duration::from_secs(q.wait.unwrap_or(25).min(50));
    Json(s.apps.changes().wait(q.epoch.as_deref(), q.after, wait).await)
}

/// An app's state on the nodes now: serving, idle or stopped, with CPU,
/// memory and counts.
#[utoipa::path(get, path = "/apps/{name}/live", tag = "apps", security(("token" = [])), params(("name" = String, Path)),
    responses((status = 200, description = "OK", body = AppLive), (status = 404, description = "Not found", body = ErrorBody)))]
async fn app_live(me: AuthUser, State(s): State<AppState>, Path(name): Path<String>) -> ApiResult<Json<AppLive>> {
    me.require(Scope::AppsRead)?;
    Ok(Json(s.live.app(&me, &name).await?))
}

#[derive(Deserialize, IntoParams)]
struct Range {
    /// `1h` (default), `24h` or `7d`.
    range: Option<String>,
}

/// An app's requests over a time range: totals, a series for charts, and
/// the busiest paths. From per-minute summaries, kept 7 days.
#[utoipa::path(get, path = "/apps/{name}/stats", tag = "apps", security(("token" = [])), params(("name" = String, Path), Range),
    responses((status = 200, description = "OK", body = AppStats), (status = 404, description = "Not found", body = ErrorBody)))]
async fn app_stats(
    me: AuthUser,
    State(s): State<AppState>,
    Path(name): Path<String>,
    Query(q): Query<Range>,
) -> ApiResult<Json<AppStats>> {
    me.require(Scope::AppsRead)?;
    Ok(Json(s.live.stats(&me, &name, q.range.as_deref().unwrap_or("1h")).await?))
}

#[derive(Deserialize, IntoParams)]
struct LogParams {
    /// The `next` of the previous page: older entries.
    before: Option<i64>,
    /// At most this many (default 50, at most 200).
    limit: Option<u64>,
    /// `2xx`, `3xx`, `4xx`, `5xx` or `errors`.
    status: Option<String>,
    /// `GET`, `POST`, ...
    method: Option<String>,
    /// Text the path (with its query) contains.
    search: Option<String>,
    /// Unix time in milliseconds: not before this.
    from: Option<i64>,
    /// Unix time in milliseconds: not after this.
    to: Option<i64>,
}

/// The request log: every request (no headers), newest first, kept 7 days
/// (`API_KEEP_LOGS`).
#[utoipa::path(get, path = "/apps/{name}/logs", tag = "apps", security(("token" = [])), params(("name" = String, Path), LogParams),
    responses((status = 200, description = "OK", body = LogPage), (status = 400, description = "A filter is invalid", body = ErrorBody),
        (status = 404, description = "Not found", body = ErrorBody)))]
async fn app_log_history(
    me: AuthUser,
    State(s): State<AppState>,
    Path(name): Path<String>,
    Query(p): Query<LogParams>,
) -> ApiResult<Json<LogPage>> {
    me.require(Scope::DataRead)?;
    let q = LogQuery {
        before: p.before,
        limit: p.limit.unwrap_or(50),
        status: p.status,
        method: p.method,
        search: p.search,
        from: p.from,
        to: p.to,
    };
    Ok(Json(s.live.logs(&me, &name, q).await?))
}

#[derive(Deserialize, IntoParams)]
struct OutputParams {
    /// The `seq` of a line: the ones before it.
    before: Option<i64>,
    /// The `seq` of a line: the ones after it. Ask again with the last one's
    /// to follow the output.
    after: Option<i64>,
    /// At most this many (default 200, at most 1000).
    limit: Option<u64>,
    /// `out`, `err`, `node` (what the node says: starts, stops, crashes) or
    /// `problems` (`err`, crashes, limits and warnings).
    kind: Option<String>,
    /// Text the line contains.
    search: Option<String>,
    /// Only from this node.
    node: Option<String>,
    /// Unix time in milliseconds: not before this.
    from: Option<i64>,
    /// Unix time in milliseconds: not after this.
    to: Option<i64>,
}

/// What the app printed, and its starts, stops and crashes: the newest lines,
/// oldest first. Kept 7 days (`API_KEEP_LOGS`), and up to 20 MB per app.
#[utoipa::path(get, path = "/apps/{name}/output", tag = "apps", security(("token" = [])), params(("name" = String, Path), OutputParams),
    responses((status = 200, description = "OK", body = OutputPage), (status = 400, description = "A filter is invalid", body = ErrorBody),
        (status = 404, description = "Not found", body = ErrorBody)))]
async fn app_output(
    me: AuthUser,
    State(s): State<AppState>,
    Path(name): Path<String>,
    Query(p): Query<OutputParams>,
) -> ApiResult<Json<OutputPage>> {
    me.require(Scope::DataRead)?;
    let q = OutputQuery {
        before: p.before,
        after: p.after,
        limit: p.limit.unwrap_or(200),
        kind: p.kind,
        search: p.search,
        node: p.node,
        from: p.from,
        to: p.to,
    };
    Ok(Json(s.live.output(&me, &name, q).await?))
}

/// Live logs: the app's requests as they finish, as server-sent events
/// (`request` events with a `RequestDto`). Nodes send them only while
/// someone is connected; closing the connection stops them. The stream ends
/// when the token or session stops working, or no longer reaches the app.
#[utoipa::path(get, path = "/apps/{name}/logs/live", tag = "apps", security(("token" = [])), params(("name" = String, Path)),
    responses((status = 200, description = "A text/event-stream of `request` events", content_type = "text/event-stream"),
        (status = 404, description = "Not found", body = ErrorBody)))]
async fn app_logs(
    me: AuthUser,
    State(s): State<AppState>,
    Path(name): Path<String>,
    parts: Parts,
) -> ApiResult<Sse<impl Stream<Item = Result<Event, Infallible>>>> {
    me.require(Scope::DataRead)?;
    let watching = s.live.watch(&me, &name).await?;
    let mut check = interval_at(Instant::now() + s.check_streams, s.check_streams);
    check.set_missed_tick_behavior(MissedTickBehavior::Delay);
    // The stream owns `watching`: when the client goes, it's dropped, and
    // the nodes stop sending this app's requests.
    let events = stream::unfold((watching, s, parts, check), |(mut w, s, parts, mut check)| async move {
        let got = loop {
            tokio::select! {
                // First, so a busy app's requests don't hold it off.
                biased;
                _ = check.tick() => {
                    if !still_allowed(&parts, &s, w.app()).await {
                        return None;
                    }
                }
                // The service is stopping: the client connects again.
                _ = s.apps.changes().stopped() => return None,
                got = w.rx.recv() => break got,
            }
        };
        let e = match got {
            Ok(r) => Event::default().event("request").json_data(&r).unwrap_or_default(),
            // The watcher fell behind and missed `n` requests.
            Err(RecvError::Lagged(n)) => Event::default().event("skipped").data(n.to_string()),
            Err(RecvError::Closed) => return None,
        };
        Some((Ok(e), (w, s, parts, check)))
    });
    Ok(Sse::new(events).keep_alive(KeepAlive::new().interval(Duration::from_secs(15))))
}

/// Whether the request that opened a stream of `app` would still be let in:
/// its token or session may have ended, or its user left the team.
async fn still_allowed(parts: &Parts, s: &AppState, app: &str) -> bool {
    let (mut parts, s, app) = (parts.clone(), s.clone(), app.to_string());
    // In a task of its own: a stream whose client stops reading isn't polled,
    // and would keep the database connection it has just then.
    let check = tokio::spawn(async move {
        let Ok(me) = AuthUser::from_request_parts(&mut parts, &s).await else { return false };
        me.require(Scope::DataRead).is_ok() && s.apps.access(&me, &app).await.is_ok()
    });
    check.await.unwrap_or(false)
}
