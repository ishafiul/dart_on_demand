use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::Json;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::model::{DrainsOf, LogDrain, NewDrain};
use crate::auth::AuthUser;
use crate::error::{ApiResult, ErrorBody};
use crate::state::AppState;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(list_log_drains, add_log_drain)).routes(routes!(remove_log_drain)).routes(routes!(test_log_drain))
}

/// Where a team's logs are sent (for its owners), or every app's (admins).
#[utoipa::path(get, path = "/log-drains", tag = "log-drains", security(("token" = [])), params(DrainsOf),
    responses((status = 200, description = "OK", body = Vec<LogDrain>), (status = 403, description = "Not an owner or admin", body = ErrorBody)))]
async fn list_log_drains(me: AuthUser, State(s): State<AppState>, Query(q): Query<DrainsOf>) -> ApiResult<Json<Vec<LogDrain>>> {
    Ok(Json(s.drains.list(&me, q.team.as_deref()).await?))
}

/// Send logs to another service from now on.
#[utoipa::path(post, path = "/log-drains", tag = "log-drains", security(("token" = [])), params(DrainsOf), request_body = NewDrain,
    responses((status = 201, description = "Added", body = LogDrain), (status = 400, description = "Not an address it can send to", body = ErrorBody),
        (status = 403, description = "Not an owner or admin", body = ErrorBody)))]
async fn add_log_drain(
    me: AuthUser,
    State(s): State<AppState>,
    Query(q): Query<DrainsOf>,
    Json(req): Json<NewDrain>,
) -> ApiResult<(StatusCode, Json<LogDrain>)> {
    Ok((StatusCode::CREATED, Json(s.drains.add(&me, q.team.as_deref(), req).await?)))
}

/// Send no more logs there.
#[utoipa::path(delete, path = "/log-drains/{id}", tag = "log-drains", security(("token" = [])), params(("id" = i64, Path)),
    responses((status = 204, description = "Removed"), (status = 404, description = "Not found", body = ErrorBody)))]
async fn remove_log_drain(me: AuthUser, State(s): State<AppState>, Path(id): Path<i64>) -> ApiResult<StatusCode> {
    s.drains.remove(&me, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Send a line that says it's a test. The answer says whether it arrived
/// (`error`).
#[utoipa::path(post, path = "/log-drains/{id}/test", tag = "log-drains", security(("token" = [])), params(("id" = i64, Path)),
    responses((status = 200, description = "Sent, or not: see error", body = LogDrain), (status = 404, description = "Not found", body = ErrorBody)))]
async fn test_log_drain(me: AuthUser, State(s): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<LogDrain>> {
    Ok(Json(s.drains.test(&me, id).await?))
}
