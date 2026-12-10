use axum::extract::State;
use axum::Json;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::model::{StartUpdate, UpdatesDto};
use crate::auth::AuthUser;
use crate::error::{ApiResult, ErrorBody};
use crate::state::AppState;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(get_updates, start_update, stop_update))
}

/// This server's release, the latest one, and the update in progress (admins).
#[utoipa::path(get, path = "/updates", tag = "updates", security(("token" = [])),
    responses((status = 200, description = "OK", body = UpdatesDto), (status = 403, description = "Not an admin", body = ErrorBody)))]
async fn get_updates(me: AuthUser, State(s): State<AppState>) -> ApiResult<Json<UpdatesDto>> {
    Ok(Json(s.updates.get(&me).await?))
}

/// Update every machine to the latest release (admins): machines that joined
/// first, then this server's. Each restarts its apps once.
#[utoipa::path(post, path = "/updates", tag = "updates", security(("token" = [])), request_body = StartUpdate,
    responses((status = 200, description = "Started", body = UpdatesDto), (status = 400, description = "Not the latest release", body = ErrorBody),
        (status = 403, description = "Not an admin", body = ErrorBody), (status = 409, description = "Nothing newer", body = ErrorBody)))]
async fn start_update(me: AuthUser, State(s): State<AppState>, Json(req): Json<StartUpdate>) -> ApiResult<Json<UpdatesDto>> {
    Ok(Json(s.updates.start(&me, &req.version).await?))
}

/// Stop telling machines to update (admins). One already updating finishes.
#[utoipa::path(delete, path = "/updates", tag = "updates", security(("token" = [])),
    responses((status = 200, description = "Stopped", body = UpdatesDto), (status = 403, description = "Not an admin", body = ErrorBody)))]
async fn stop_update(me: AuthUser, State(s): State<AppState>) -> ApiResult<Json<UpdatesDto>> {
    Ok(Json(s.updates.stop(&me).await?))
}
