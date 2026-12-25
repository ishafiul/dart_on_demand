use axum::extract::{Path, State};
use axum::Json;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::model::{EnvChange, EnvChanged, EnvKey, EnvVar, NodeEnv, PreviewEnvChange, PreviewEnvChanged};
use crate::auth::scope::Scope;
use crate::auth::{AuthNode, AuthUser};
use crate::error::{ApiResult, ErrorBody};
use crate::state::AppState;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(list_env, change_env)).routes(routes!(list_preview_env, change_preview_env)).routes(routes!(node_env)).routes(routes!(node_env_key))
}

/// An app's env variables: names, never values.
#[utoipa::path(get, path = "/apps/{name}/env", tag = "env", security(("token" = [])),
    params(("name" = String, Path)),
    responses((status = 200, description = "OK", body = Vec<EnvVar>), (status = 404, description = "Not found", body = ErrorBody)))]
async fn list_env(me: AuthUser, State(s): State<AppState>, Path(name): Path<String>) -> ApiResult<Json<Vec<EnvVar>>> {
    me.require(Scope::AppsRead)?;
    Ok(Json(s.secrets.list(&me, &name).await?))
}

/// Set and remove env variables. Values are encrypted and can't be read
/// back; a live app restarts with them (same build) within a poll.
#[utoipa::path(patch, path = "/apps/{name}/env", tag = "env", security(("token" = [])),
    params(("name" = String, Path)), request_body = EnvChange,
    responses((status = 200, description = "OK", body = EnvChanged), (status = 400, description = "The request is invalid", body = ErrorBody), (status = 404, description = "Not found", body = ErrorBody)))]
async fn change_env(
    me: AuthUser,
    State(s): State<AppState>,
    Path(name): Path<String>,
    Json(req): Json<EnvChange>,
) -> ApiResult<Json<EnvChanged>> {
    me.require(Scope::EnvWrite)?;
    Ok(Json(s.secrets.change(&me, &name, req).await?))
}

/// The env variables an app's previews get: names, never values.
#[utoipa::path(get, path = "/apps/{name}/preview-env", tag = "env", security(("token" = [])),
    params(("name" = String, Path)),
    responses((status = 200, description = "OK", body = Vec<EnvVar>), (status = 404, description = "Not found", body = ErrorBody)))]
async fn list_preview_env(me: AuthUser, State(s): State<AppState>, Path(name): Path<String>) -> ApiResult<Json<Vec<EnvVar>>> {
    me.require(Scope::AppsRead)?;
    Ok(Json(s.secrets.list_for_previews(&me, &name).await?))
}

/// Set and remove env variables for an app's previews. A preview gets them
/// with its next deploy.
#[utoipa::path(patch, path = "/apps/{name}/preview-env", tag = "env", security(("token" = [])),
    params(("name" = String, Path)), request_body = PreviewEnvChange,
    responses((status = 200, description = "OK", body = PreviewEnvChanged), (status = 400, description = "The request is invalid", body = ErrorBody), (status = 404, description = "Not found", body = ErrorBody)))]
async fn change_preview_env(
    me: AuthUser,
    State(s): State<AppState>,
    Path(name): Path<String>,
    Json(req): Json<PreviewEnvChange>,
) -> ApiResult<Json<PreviewEnvChanged>> {
    me.require(Scope::EnvWrite)?;
    Ok(Json(s.secrets.change_for_previews(&me, &name, req).await?))
}

/// For nodes (node token): an app's env values, to start it with.
#[utoipa::path(get, path = "/node/apps/{name}/env", tag = "nodes", security(("node_token" = [])),
    params(("name" = String, Path)),
    responses((status = 200, description = "OK", body = NodeEnv), (status = 401, description = "Not signed in, or the token is invalid", body = ErrorBody), (status = 404, description = "Not found", body = ErrorBody)))]
async fn node_env(node: AuthNode, State(s): State<AppState>, Path(name): Path<String>) -> ApiResult<Json<NodeEnv>> {
    Ok(Json(s.secrets.for_node(&node, &name).await?))
}

/// For nodes (node token): the key that opens app secrets sealed in the
/// bucket. A node fetches it once and keeps it, so it starts apps with
/// secrets while this service is down.
#[utoipa::path(get, path = "/node/env-key", tag = "nodes", security(("node_token" = [])),
    responses((status = 200, description = "OK", body = EnvKey), (status = 401, description = "Not signed in, or the token is invalid", body = ErrorBody)))]
async fn node_env_key(_node: AuthNode, State(s): State<AppState>) -> ApiResult<Json<EnvKey>> {
    Ok(Json(EnvKey { key: s.secrets.env_key().await?.to_hex() }))
}
