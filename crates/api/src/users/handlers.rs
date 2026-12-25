use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::options;
use axum::Json;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::model::{
    Account, ChangeEmail, ChangePassword, ConfirmEmail, CreateUser, CreatedUser, EmailChanged, Invite, InviteRequest, Me, ResetRequest,
    UpdateUser,
};
use crate::auth::{AuthUser, SignedIn};
use crate::error::{ApiResult, ErrorBody};
use crate::login::session::MaybeSession;
use crate::login::throttle::ClientIp;
use crate::state::AppState;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(me))
        .routes(routes!(change_password))
        .routes(routes!(change_email))
        .routes(routes!(confirm_email))
        .routes(routes!(request_reset))
        .routes(routes!(list_users, create_user))
        .routes(routes!(update_user, delete_user))
        .routes(routes!(invite_user))
        .routes(routes!(request_invite))
        .route("/invite-requests", options(request_invite_preflight))
}

/// CORS headers for a page on one of `API_SITE_ORIGINS`; none for any
/// other origin, so the browser keeps other sites out.
fn site_cors(s: &AppState, headers: &HeaderMap, resp: &mut Response) {
    let origin = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok());
    let h = resp.headers_mut();
    h.insert(header::VARY, HeaderValue::from_static("origin"));
    if let Some(o) = s.users.site_origin(origin).and_then(|o| HeaderValue::from_str(o).ok()) {
        h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, o);
        h.insert(header::ACCESS_CONTROL_ALLOW_METHODS, HeaderValue::from_static("POST"));
        h.insert(header::ACCESS_CONTROL_ALLOW_HEADERS, HeaderValue::from_static("content-type"));
        h.insert(header::ACCESS_CONTROL_MAX_AGE, HeaderValue::from_static("86400"));
    }
}

/// The browser's check before a page on another site sends a request.
async fn request_invite_preflight(State(s): State<AppState>, headers: HeaderMap) -> Response {
    let mut resp = StatusCode::NO_CONTENT.into_response();
    site_cors(&s, &headers, &mut resp);
    resp
}

/// Ask for an account (no sign-in): the server's admins get an email with
/// who asked and how to add them. 503 when the server doesn't send email.
/// Pages on `API_SITE_ORIGINS` may call it from the browser.
#[utoipa::path(post, path = "/invite-requests", tag = "users", request_body = InviteRequest,
    responses((status = 202, description = "Sent to the admins"), (status = 400, description = "Not an email address", body = ErrorBody),
        (status = 429, description = "Too many requests from this address lately; see Retry-After", body = ErrorBody),
        (status = 503, description = "This server doesn't send email", body = ErrorBody)))]
async fn request_invite(State(s): State<AppState>, ClientIp(ip): ClientIp, headers: HeaderMap, Json(req): Json<InviteRequest>) -> Response {
    let mut resp = match s.users.request_invite(req, ip).await {
        Ok(()) => StatusCode::ACCEPTED.into_response(),
        Err(e) => e.into_response(),
    };
    // Errors too, so the page can show why (429, 503).
    site_cors(&s, &headers, &mut resp);
    resp
}

/// Who you are signed in as, and your teams.
#[utoipa::path(get, path = "/me", tag = "users", security(("token" = [])),
    responses((status = 200, description = "OK", body = Me), (status = 401, description = "Not signed in, or the token is invalid", body = ErrorBody)))]
async fn me(SignedIn(me): SignedIn, State(s): State<AppState>) -> ApiResult<Json<Me>> {
    Ok(Json(s.users.me(&me).await?))
}

/// Change your own password. Your other sessions end. A wrong current password counts as a failed
/// sign-in.
#[utoipa::path(put, path = "/me/password", tag = "users", security(("token" = [])), request_body = ChangePassword,
    responses((status = 204, description = "Changed"), (status = 400, description = "The current password is wrong, or the new one too weak", body = ErrorBody),
        (status = 429, description = "Too many failed attempts; see Retry-After", body = ErrorBody)))]
async fn change_password(
    me: AuthUser,
    session: MaybeSession,
    State(s): State<AppState>,
    ClientIp(ip): ClientIp,
    Json(req): Json<ChangePassword>,
) -> ApiResult<StatusCode> {
    s.users.change_password(&me, req, session.raw.as_deref(), ip).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Change the email address you sign in with. A link goes to the new one;
/// nothing changes until it's opened.
#[utoipa::path(post, path = "/me/email", tag = "users", security(("token" = [])), request_body = ChangeEmail,
    responses((status = 202, description = "Sent"), (status = 400, description = "Not an email address, or the password is wrong", body = ErrorBody),
        (status = 409, description = "That address has an account", body = ErrorBody), (status = 429, description = "Too many attempts; see Retry-After", body = ErrorBody),
        (status = 503, description = "This server doesn't send email, or it couldn't be sent", body = ErrorBody)))]
async fn change_email(me: AuthUser, State(s): State<AppState>, ClientIp(ip): ClientIp, Json(req): Json<ChangeEmail>) -> ApiResult<StatusCode> {
    s.users.change_email(&me, &req.email, &req.password, ip).await?;
    Ok(StatusCode::ACCEPTED)
}

/// Confirm a new email address with the code from its link (no sign-in
/// needed). The old address is told.
#[utoipa::path(post, path = "/email-changes", tag = "users", request_body = ConfirmEmail,
    responses((status = 200, description = "Changed", body = EmailChanged), (status = 404, description = "Invalid, used or expired", body = ErrorBody),
        (status = 409, description = "The address got an account meanwhile", body = ErrorBody)))]
async fn confirm_email(State(s): State<AppState>, Json(req): Json<ConfirmEmail>) -> ApiResult<Json<EmailChanged>> {
    Ok(Json(EmailChanged { email: s.users.confirm_email(&req.code).await? }))
}

/// Email a link to set a new password, good for an hour (no sign-in
/// needed). The answer doesn't say whether the address has an account.
#[utoipa::path(post, path = "/password-resets", tag = "users", request_body = ResetRequest,
    responses((status = 202, description = "Sent, if the address has an account"), (status = 400, description = "Not an email address", body = ErrorBody),
        (status = 429, description = "Too many requests lately; see Retry-After", body = ErrorBody), (status = 503, description = "This server doesn't send email", body = ErrorBody)))]
async fn request_reset(State(s): State<AppState>, ClientIp(ip): ClientIp, Json(req): Json<ResetRequest>) -> ApiResult<StatusCode> {
    s.users.request_reset(&req.email, ip).await?;
    Ok(StatusCode::ACCEPTED)
}

/// Every user, with their teams (admins only).
#[utoipa::path(get, path = "/users", tag = "users", security(("token" = [])),
    responses((status = 200, description = "OK", body = Vec<Account>), (status = 403, description = "Not allowed", body = ErrorBody)))]
async fn list_users(me: AuthUser, State(s): State<AppState>) -> ApiResult<Json<Vec<Account>>> {
    Ok(Json(s.users.list(&me).await?))
}

/// Make someone an admin, or not, or change their email address (admins
/// only). The last admin stays one.
#[utoipa::path(patch, path = "/users/{email}", tag = "users", security(("token" = [])), params(("email" = String, Path)),
    request_body = UpdateUser,
    responses((status = 200, description = "OK", body = Account), (status = 403, description = "Not allowed", body = ErrorBody),
        (status = 404, description = "Not found", body = ErrorBody), (status = 409, description = "They're the only admin, or the address has an account", body = ErrorBody)))]
async fn update_user(
    me: AuthUser,
    State(s): State<AppState>,
    Path(email): Path<String>,
    Json(req): Json<UpdateUser>,
) -> ApiResult<Json<Account>> {
    Ok(Json(s.users.update(&me, &email, req).await?))
}

/// Remove an account, its tokens and sessions (admins only). Refused for
/// yourself, for the only owner of a team others are in, and for the only
/// member of a team that still has apps.
#[utoipa::path(delete, path = "/users/{email}", tag = "users", security(("token" = [])), params(("email" = String, Path)),
    responses((status = 204, description = "Removed"), (status = 403, description = "Not allowed", body = ErrorBody),
        (status = 404, description = "Not found", body = ErrorBody), (status = 409, description = "Would leave a team without anyone to run it", body = ErrorBody)))]
async fn delete_user(me: AuthUser, State(s): State<AppState>, Path(email): Path<String>) -> ApiResult<StatusCode> {
    s.users.delete(&me, &email).await?;
    Ok(StatusCode::NO_CONTENT)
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
