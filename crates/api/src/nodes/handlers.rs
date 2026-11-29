use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::model::{CreateNode, CreatedNode, NodeDto};
use crate::auth::AuthUser;
use crate::error::{ApiResult, ErrorBody};
use crate::state::AppState;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(list_nodes, create_node)).routes(routes!(remove_node))
}

/// Every node (admins only).
#[utoipa::path(get, path = "/nodes", tag = "nodes", security(("token" = [])),
    responses((status = 200, description = "OK", body = Vec<NodeDto>), (status = 403, description = "Not allowed", body = ErrorBody)))]
async fn list_nodes(me: AuthUser, State(s): State<AppState>) -> ApiResult<Json<Vec<NodeDto>>> {
    Ok(Json(s.nodes.list(&me).await?))
}

/// Add a node (admins only). The response has its token, for the node's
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

/// Remove a node; its token stops working at once (admins only).
#[utoipa::path(delete, path = "/nodes/{name}", tag = "nodes", security(("token" = [])),
    params(("name" = String, Path)),
    responses((status = 204, description = "Done, no content"), (status = 404, description = "Not found", body = ErrorBody)))]
async fn remove_node(me: AuthUser, State(s): State<AppState>, Path(name): Path<String>) -> ApiResult<StatusCode> {
    s.nodes.remove(&me, &name).await?;
    Ok(StatusCode::NO_CONTENT)
}
