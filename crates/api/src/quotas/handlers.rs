use axum::extract::{Path, State};
use axum::Json;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::model::{Quota, QuotasDto, TeamQuota};
use crate::auth::AuthUser;
use crate::error::{ApiResult, ErrorBody};
use crate::state::AppState;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(get_quotas, set_default_quota)).routes(routes!(get_team_quota, set_team_quota))
}

/// Every team's quotas and what it uses (admins).
#[utoipa::path(get, path = "/quotas", tag = "quotas", security(("token" = [])),
    responses((status = 200, description = "OK", body = QuotasDto), (status = 403, description = "Not an admin", body = ErrorBody)))]
async fn get_quotas(me: AuthUser, State(s): State<AppState>) -> ApiResult<Json<QuotasDto>> {
    Ok(Json(s.quotas.all(&me).await?))
}

/// Set the quotas of teams without their own (admins).
#[utoipa::path(put, path = "/quotas", tag = "quotas", security(("token" = [])), request_body = Quota,
    responses((status = 200, description = "Set", body = QuotasDto), (status = 400, description = "A number is invalid", body = ErrorBody),
        (status = 403, description = "Not an admin", body = ErrorBody)))]
async fn set_default_quota(me: AuthUser, State(s): State<AppState>, Json(q): Json<Quota>) -> ApiResult<Json<QuotasDto>> {
    s.quotas.set(&me, None, q).await?;
    Ok(Json(s.quotas.all(&me).await?))
}

/// Your team's quotas and what it uses.
#[utoipa::path(get, path = "/teams/{team}/quota", tag = "quotas", security(("token" = [])), params(("team" = String, Path)),
    responses((status = 200, description = "OK", body = TeamQuota), (status = 404, description = "Not found", body = ErrorBody)))]
async fn get_team_quota(me: AuthUser, State(s): State<AppState>, Path(team): Path<String>) -> ApiResult<Json<TeamQuota>> {
    Ok(Json(s.quotas.team(&me, &team).await?))
}

/// Set a team's own quotas (admins). What it uses over them stays, but it
/// gets no more.
#[utoipa::path(put, path = "/teams/{team}/quota", tag = "quotas", security(("token" = [])), params(("team" = String, Path)), request_body = Quota,
    responses((status = 200, description = "Set", body = TeamQuota), (status = 400, description = "A number is invalid", body = ErrorBody),
        (status = 403, description = "Not an admin", body = ErrorBody), (status = 404, description = "Not found", body = ErrorBody)))]
async fn set_team_quota(
    me: AuthUser,
    State(s): State<AppState>,
    Path(team): Path<String>,
    Json(q): Json<Quota>,
) -> ApiResult<Json<TeamQuota>> {
    s.quotas.set(&me, Some(&team), q).await?;
    Ok(Json(s.quotas.team(&me, &team).await?))
}
