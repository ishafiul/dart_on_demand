use axum::extract::State;
use axum::Json;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::model::BackupsDto;
use crate::auth::AuthUser;
use crate::error::{ApiResult, ErrorBody};
use crate::state::AppState;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(get_backups, back_up))
}

/// The backups of the deploy service's database and secrets key (admins).
#[utoipa::path(get, path = "/backups", tag = "backups", security(("token" = [])),
    responses((status = 200, description = "OK", body = BackupsDto), (status = 403, description = "Not an admin", body = ErrorBody)))]
async fn get_backups(me: AuthUser, State(s): State<AppState>) -> ApiResult<Json<BackupsDto>> {
    Ok(Json(s.backups.get(&me).await?))
}

/// Make a backup now (admins).
#[utoipa::path(post, path = "/backups", tag = "backups", security(("token" = [])),
    responses((status = 200, description = "Made", body = BackupsDto), (status = 403, description = "Not an admin", body = ErrorBody),
        (status = 503, description = "It failed; the message says why", body = ErrorBody)))]
async fn back_up(me: AuthUser, State(s): State<AppState>) -> ApiResult<Json<BackupsDto>> {
    Ok(Json(s.backups.start(&me).await?))
}
