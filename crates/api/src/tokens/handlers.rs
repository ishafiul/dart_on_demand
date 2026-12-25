use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::model::{CreateToken, CreatedToken, TokenDto};
use crate::auth::scope::Scope;
use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult, ErrorBody};
use crate::state::AppState;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list_tokens, create_token))
        .routes(routes!(revoke_current))
        .routes(routes!(revoke_token))
}

/// Your tokens.
#[utoipa::path(get, path = "/tokens", tag = "tokens", security(("token" = [])),
    responses((status = 200, description = "OK", body = Vec<TokenDto>), (status = 401, description = "Not signed in, or the token is invalid", body = ErrorBody)))]
async fn list_tokens(me: AuthUser, State(s): State<AppState>) -> ApiResult<Json<Vec<TokenDto>>> {
    Ok(Json(s.tokens.list(&me).await?))
}

/// Create a token, e.g. for CI. The response is the only time it's shown.
#[utoipa::path(post, path = "/tokens", tag = "tokens", security(("token" = [])), request_body = CreateToken,
    responses((status = 201, description = "Created", body = CreatedToken), (status = 400, description = "The request is invalid", body = ErrorBody), (status = 401, description = "Not signed in, or the token is invalid", body = ErrorBody)))]
async fn create_token(
    me: AuthUser,
    State(s): State<AppState>,
    Json(req): Json<CreateToken>,
) -> ApiResult<(StatusCode, Json<CreatedToken>)> {
    me.require(Scope::TokensWrite)?;
    let only = s.apps.only(&me, req.team.as_deref(), req.app.as_deref()).await?;
    Ok((StatusCode::CREATED, Json(s.tokens.create(&me, req, only).await?)))
}

/// Revoke the token this request is made with (`dod logout`), and the tokens
/// made with it. Needs no scope.
#[utoipa::path(delete, path = "/tokens/current", tag = "tokens", security(("token" = [])),
    responses((status = 204, description = "Done, no content"), (status = 401, description = "Not signed in, or the token is invalid", body = ErrorBody)))]
async fn revoke_current(me: AuthUser, State(s): State<AppState>) -> ApiResult<StatusCode> {
    if me.is_session() {
        return Err(ApiError::BadRequest("this is a console session, not a token: sign out instead".into()));
    }
    s.tokens.revoke(&me, me.token_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Revoke one of your tokens, and the tokens made with it. They stop working
/// at once.
#[utoipa::path(delete, path = "/tokens/{id}", tag = "tokens", security(("token" = [])),
    params(("id" = i64, Path)),
    responses((status = 204, description = "Done, no content"), (status = 404, description = "Not found", body = ErrorBody)))]
async fn revoke_token(me: AuthUser, State(s): State<AppState>, Path(id): Path<i64>) -> ApiResult<StatusCode> {
    if id != me.token_id {
        me.require(Scope::TokensWrite)?;
    }
    s.tokens.revoke(&me, id).await?;
    Ok(StatusCode::NO_CONTENT)
}
