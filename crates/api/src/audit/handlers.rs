use axum::extract::{Path, Query, State};
use axum::Json;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::model::{AuditEntry, AuditQuery};
use crate::auth::scope::Scope;
use crate::auth::AuthUser;
use crate::error::{ApiResult, ErrorBody};
use crate::state::AppState;
use crate::teams::Role;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(audit_log)).routes(routes!(team_audit_log))
}

/// Who did what on this server, newest first, 100 at a time (admins only).
#[utoipa::path(get, path = "/audit-log", tag = "audit", security(("token" = [])), params(AuditQuery),
    responses((status = 200, description = "OK", body = Vec<AuditEntry>), (status = 403, description = "Not an admin", body = ErrorBody)))]
async fn audit_log(me: AuthUser, State(s): State<AppState>, Query(q): Query<AuditQuery>) -> ApiResult<Json<Vec<AuditEntry>>> {
    me.require_admin()?;
    Ok(Json(super::page(&s.db, None, q).await?))
}

/// Who did what in a team and to its apps, newest first, 100 at a time
/// (owners only).
#[utoipa::path(get, path = "/teams/{team}/audit-log", tag = "audit", security(("token" = [])),
    params(("team" = String, Path), AuditQuery),
    responses((status = 200, description = "OK", body = Vec<AuditEntry>), (status = 403, description = "Not an owner", body = ErrorBody), (status = 404, description = "Not found", body = ErrorBody)))]
async fn team_audit_log(
    me: AuthUser,
    State(s): State<AppState>,
    Path(team): Path<String>,
    Query(q): Query<AuditQuery>,
) -> ApiResult<Json<Vec<AuditEntry>>> {
    me.require(Scope::TeamsWrite)?;
    let t = s.teams.access(&me, &team, Role::Owner).await?;
    Ok(Json(super::page(&s.db, Some(t.id), q).await?))
}
