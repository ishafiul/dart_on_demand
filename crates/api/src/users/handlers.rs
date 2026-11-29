use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::model::{CreateUser, CreatedUser, Invite, Me, UserDto};
use crate::auth::AuthUser;
use crate::error::{ApiResult, ErrorBody};
use crate::state::AppState;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(me)).routes(routes!(list_users, create_user)).routes(routes!(invite_user))
}

/// Who you are signed in as, and your teams.
#[utoipa::path(get, path = "/me", tag = "users", security(("token" = [])),
    responses((status = 200, description = "OK", body = Me), (status = 401, description = "Not signed in, or the token is invalid", body = ErrorBody)))]
async fn me(me: AuthUser, State(s): State<AppState>) -> ApiResult<Json<Me>> {
    Ok(Json(s.users.me(&me).await?))
}

/// Every user (admins only).
#[utoipa::path(get, path = "/users", tag = "users", security(("token" = [])),
    responses((status = 200, description = "OK", body = Vec<UserDto>), (status = 403, description = "Not allowed", body = ErrorBody)))]
async fn list_users(me: AuthUser, State(s): State<AppState>) -> ApiResult<Json<Vec<UserDto>>> {
    Ok(Json(s.users.list(&me).await?))
}

/// Add a user (admins only). They get a personal team, and the response has
/// their first token: hand it to them for `dod login`.
#[utoipa::path(post, path = "/users", tag = "users", security(("token" = [])), request_body = CreateUser,
    responses((status = 201, description = "Created", body = CreatedUser), (status = 403, description = "Not allowed", body = ErrorBody), (status = 409, description = "Conflicts with the current state", body = ErrorBody)))]
async fn create_user(
    me: AuthUser,
    State(s): State<AppState>,
    Json(req): Json<CreateUser>,
) -> ApiResult<(StatusCode, Json<CreatedUser>)> {
    Ok((StatusCode::CREATED, Json(s.users.create(Some(&me), req).await?)))
}

/// A new link for someone to set (or reset) their password (admins only).
#[utoipa::path(post, path = "/users/{email}/invite", tag = "users", security(("token" = [])),
    params(("email" = String, Path)),
    responses((status = 200, description = "OK", body = Invite), (status = 403, description = "Not allowed", body = ErrorBody), (status = 404, description = "Not found", body = ErrorBody)))]
async fn invite_user(me: AuthUser, State(s): State<AppState>, Path(email): Path<String>) -> ApiResult<Json<Invite>> {
    Ok(Json(s.users.invite(&me, &email).await?))
}
