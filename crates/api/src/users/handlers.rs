use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::model::{CreateUser, CreatedUser, Invite, InviteRequest, Me, UserDto};
use crate::auth::AuthUser;
use crate::error::{ApiResult, ErrorBody};
use crate::login::throttle::ClientIp;
use crate::state::AppState;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(me)).routes(routes!(list_users, create_user)).routes(routes!(invite_user)).routes(routes!(request_invite))
}

/// Ask for an account (no sign-in): the server's admins get an email with
/// who asked and how to add them. 503 when the server doesn't send email.
#[utoipa::path(post, path = "/invite-requests", tag = "users", request_body = InviteRequest,
    responses((status = 202, description = "Sent to the admins"), (status = 400, description = "Not an email address", body = ErrorBody),
        (status = 429, description = "Too many requests from this address lately; see Retry-After", body = ErrorBody),
        (status = 503, description = "This server doesn't send email", body = ErrorBody)))]
async fn request_invite(State(s): State<AppState>, ClientIp(ip): ClientIp, Json(req): Json<InviteRequest>) -> ApiResult<StatusCode> {
    s.users.request_invite(req, ip).await?;
    Ok(StatusCode::ACCEPTED)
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

/// Add a user (admins only). They get a personal team and, when the server
/// sends email, an email with the link to set their password. The response
/// has the link and their first token too.
#[utoipa::path(post, path = "/users", tag = "users", security(("token" = [])), request_body = CreateUser,
    responses((status = 201, description = "Created", body = CreatedUser), (status = 403, description = "Not allowed", body = ErrorBody), (status = 409, description = "Conflicts with the current state", body = ErrorBody)))]
async fn create_user(
    me: AuthUser,
    State(s): State<AppState>,
    Json(req): Json<CreateUser>,
) -> ApiResult<(StatusCode, Json<CreatedUser>)> {
    Ok((StatusCode::CREATED, Json(s.users.create(Some(&me), req).await?)))
}

/// A new link for someone to set (or reset) their password (admins only),
/// emailed to them when the server sends email.
#[utoipa::path(post, path = "/users/{email}/invite", tag = "users", security(("token" = [])),
    params(("email" = String, Path)),
    responses((status = 200, description = "OK", body = Invite), (status = 403, description = "Not allowed", body = ErrorBody), (status = 404, description = "Not found", body = ErrorBody)))]
async fn invite_user(me: AuthUser, State(s): State<AppState>, Path(email): Path<String>) -> ApiResult<Json<Invite>> {
    Ok(Json(s.users.invite(&me, &email).await?))
}
