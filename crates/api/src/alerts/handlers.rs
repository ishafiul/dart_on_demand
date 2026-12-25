use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::Json;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::model::{AlertSettings, AlertWebhook, AlertsDto, AlertsOf, ChangeAlerts, NewWebhook, SettingsOf};
use crate::auth::AuthUser;
use crate::error::{ApiResult, ErrorBody};
use crate::state::AppState;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list_alerts))
        .routes(routes!(alert_settings, change_alert_settings))
        .routes(routes!(add_alert_webhook))
        .routes(routes!(remove_alert_webhook))
        .routes(routes!(test_alert_webhook))
}

/// Problems with your apps, and for admins with the server.
#[utoipa::path(get, path = "/alerts", tag = "alerts", security(("token" = [])), params(AlertsOf),
    responses((status = 200, description = "OK", body = AlertsDto), (status = 404, description = "No such team", body = ErrorBody)))]
async fn list_alerts(me: AuthUser, State(s): State<AppState>, Query(q): Query<AlertsOf>) -> ApiResult<Json<AlertsDto>> {
    Ok(Json(s.alerts.list(&me, q.team.as_deref()).await?))
}

/// Who is told about a team's problems (its owners), or the server's
/// (admins).
#[utoipa::path(get, path = "/alerts/settings", tag = "alerts", security(("token" = [])), params(SettingsOf),
    responses((status = 200, description = "OK", body = AlertSettings), (status = 403, description = "Not an owner or admin", body = ErrorBody)))]
async fn alert_settings(me: AuthUser, State(s): State<AppState>, Query(q): Query<SettingsOf>) -> ApiResult<Json<AlertSettings>> {
    Ok(Json(s.alerts.settings(&me, q.team.as_deref()).await?))
}

/// Turn alerts by email on or off.
#[utoipa::path(patch, path = "/alerts/settings", tag = "alerts", security(("token" = [])), params(SettingsOf), request_body = ChangeAlerts,
    responses((status = 200, description = "Changed", body = AlertSettings), (status = 403, description = "Not an owner or admin", body = ErrorBody)))]
async fn change_alert_settings(
    me: AuthUser,
    State(s): State<AppState>,
    Query(q): Query<SettingsOf>,
    Json(req): Json<ChangeAlerts>,
) -> ApiResult<Json<AlertSettings>> {
    Ok(Json(s.alerts.set_email(&me, q.team.as_deref(), req.email).await?))
}

/// Send alerts to an address too: Slack's, Discord's or your own.
#[utoipa::path(post, path = "/alerts/webhooks", tag = "alerts", security(("token" = [])), params(SettingsOf), request_body = NewWebhook,
    responses((status = 201, description = "Added", body = AlertWebhook), (status = 400, description = "Not an address it can send to", body = ErrorBody),
        (status = 403, description = "Not an owner or admin", body = ErrorBody)))]
async fn add_alert_webhook(
    me: AuthUser,
    State(s): State<AppState>,
    Query(q): Query<SettingsOf>,
    Json(req): Json<NewWebhook>,
) -> ApiResult<(StatusCode, Json<AlertWebhook>)> {
    Ok((StatusCode::CREATED, Json(s.alerts.add_webhook(&me, q.team.as_deref(), &req.url).await?)))
}

/// Send no more alerts there.
#[utoipa::path(delete, path = "/alerts/webhooks/{id}", tag = "alerts", security(("token" = [])), params(("id" = i64, Path)),
    responses((status = 204, description = "Removed"), (status = 404, description = "Not found", body = ErrorBody)))]
async fn remove_alert_webhook(me: AuthUser, State(s): State<AppState>, Path(id): Path<i64>) -> ApiResult<StatusCode> {
    s.alerts.remove_webhook(&me, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Send a test message there. The answer says whether it arrived
/// (`last_error`).
#[utoipa::path(post, path = "/alerts/webhooks/{id}/test", tag = "alerts", security(("token" = [])), params(("id" = i64, Path)),
    responses((status = 200, description = "Sent, or not: see last_error", body = AlertWebhook), (status = 404, description = "Not found", body = ErrorBody)))]
async fn test_alert_webhook(me: AuthUser, State(s): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<AlertWebhook>> {
    Ok(Json(s.alerts.test_webhook(&me, id).await?))
}
