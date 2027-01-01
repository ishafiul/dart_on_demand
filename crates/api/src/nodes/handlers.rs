use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::model::{CreateNode, CreatedNode, NodeConfig, NodeDto, ReplaceToken, StorageDto, UpdateNode};
use crate::auth::{AuthNode, AuthUser};
use crate::error::{ApiResult, ErrorBody};
use crate::state::AppState;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list_nodes, create_node))
        .routes(routes!(update_node, remove_node))
        .routes(routes!(replace_node_token))
        .routes(routes!(storage))
        .routes(routes!(node_config))
        .routes(routes!(super::links::node_peers))
        .routes(routes!(super::links::fleet, super::links::update_fleet))
}

/// Pause a node (it stops its apps and serves none) or resume it (admins
/// only). The node follows within a few seconds.
#[utoipa::path(patch, path = "/nodes/{name}", tag = "nodes", security(("token" = [])), params(("name" = String, Path)),
    request_body = UpdateNode,
    responses((status = 200, description = "OK", body = NodeDto), (status = 403, description = "Not allowed", body = ErrorBody),
        (status = 404, description = "Not found", body = ErrorBody)))]
async fn update_node(
    me: AuthUser,
    State(s): State<AppState>,
    Path(name): Path<String>,
    Json(req): Json<UpdateNode>,
) -> ApiResult<Json<NodeDto>> {
    let mut n = s.nodes.update(&me, &name, req).await?;
    n.live = s.live.node(&n.name);
    Ok(Json(n))
}

/// Where apps are stored (admins only). Never the keys.
#[utoipa::path(get, path = "/storage", tag = "nodes", security(("token" = [])),
    responses((status = 200, description = "OK", body = StorageDto), (status = 403, description = "Not allowed", body = ErrorBody)))]
async fn storage(me: AuthUser, State(s): State<AppState>) -> ApiResult<Json<StorageDto>> {
    Ok(Json(s.nodes.storage(&me)?))
}

/// For nodes (node token): the shared bucket and its keys, so a new
/// machine can join (`install.sh --join`). 409 while apps are in a folder.
#[utoipa::path(get, path = "/node/config", tag = "nodes", security(("node_token" = [])),
    responses((status = 200, description = "OK", body = NodeConfig), (status = 401, description = "Not a node token", body = ErrorBody),
        (status = 409, description = "Apps are in a folder on the server, which other machines can't read", body = ErrorBody)))]
async fn node_config(_node: AuthNode, State(s): State<AppState>) -> ApiResult<Json<NodeConfig>> {
    Ok(Json(s.nodes.config()?))
}

/// Every node (admins only).
#[utoipa::path(get, path = "/nodes", tag = "nodes", security(("token" = [])),
    responses((status = 200, description = "OK", body = Vec<NodeDto>), (status = 403, description = "Not allowed", body = ErrorBody)))]
async fn list_nodes(me: AuthUser, State(s): State<AppState>) -> ApiResult<Json<Vec<NodeDto>>> {
    let mut all = s.nodes.list(&me).await?;
    for n in &mut all {
        n.live = s.live.node(&n.name);
    }
    Ok(Json(all))
}

/// Add a node (admins only, and not with a token that expires or has fewer
/// scopes than `dod login`'s). The response has its token, for the node's
/// RUNTIME_NODE_TOKEN.
#[utoipa::path(post, path = "/nodes", tag = "nodes", security(("token" = [])), request_body = CreateNode,
    responses((status = 201, description = "Created", body = CreatedNode), (status = 403, description = "Not allowed", body = ErrorBody), (status = 409, description = "Conflicts with the current state", body = ErrorBody)))]
async fn create_node(
    me: AuthUser,
    State(s): State<AppState>,
    Json(req): Json<CreateNode>,
) -> ApiResult<(StatusCode, Json<CreatedNode>)> {
    Ok((StatusCode::CREATED, Json(s.nodes.create(Some(&me), req).await?)))
}

/// Give a node a new token (as for adding one), such as when who added it
/// isn't an admin any more. The old one stops working at once, and the key that opens
/// app secrets in the bucket is replaced. Run the join command on the
/// machine: until then its apps run on, but it hears of no changes.
#[utoipa::path(post, path = "/nodes/{name}/token", tag = "nodes", security(("token" = [])),
    params(("name" = String, Path)), request_body = ReplaceToken,
    responses((status = 200, description = "OK", body = CreatedNode), (status = 403, description = "Not allowed", body = ErrorBody), (status = 404, description = "Not found", body = ErrorBody), (status = 409, description = "Conflicts with the current state", body = ErrorBody)))]
async fn replace_node_token(
    me: AuthUser,
    State(s): State<AppState>,
    Path(name): Path<String>,
    Json(req): Json<ReplaceToken>,
) -> ApiResult<Json<CreatedNode>> {
    let n = s.nodes.replace_token(&me, &name, req).await?;
    s.secrets.seal_soon();
    Ok(Json(n))
}

/// Remove a node (admins only). Its token stops working at once, and the
/// key that opens app secrets in the bucket is replaced. The machine still
/// has the bucket's S3 keys: change those if it isn't yours any more.
#[utoipa::path(delete, path = "/nodes/{name}", tag = "nodes", security(("token" = [])),
    params(("name" = String, Path)),
    responses((status = 204, description = "Done, no content"), (status = 404, description = "Not found", body = ErrorBody)))]
async fn remove_node(me: AuthUser, State(s): State<AppState>, Path(name): Path<String>) -> ApiResult<StatusCode> {
    s.nodes.remove(&me, &name).await?;
    s.live.forget(&name);
    s.secrets.seal_soon();
    Ok(StatusCode::NO_CONTENT)
}
