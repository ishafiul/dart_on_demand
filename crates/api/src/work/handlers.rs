use std::time::Duration;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use store::work::Done;
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::auth::AuthNode;
use crate::error::ErrorBody;
use crate::state::AppState;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(node_work)).routes(routes!(node_work_done))
}

#[derive(Deserialize, IntoParams)]
struct Ask {
    /// What this node calls itself in the bucket (its `node-id`).
    node: String,
    /// Seconds to wait for work (default 25, at most 50).
    wait: Option<u64>,
}

/// A change to make to what an app stores.
#[derive(ToSchema)]
#[allow(dead_code)]
struct NodeJob {
    id: String,
    app: String,
    /// `{"do": "kv_put", ...}`.
    #[schema(value_type = Object)]
    task: serde_json::Value,
}

/// How a change went.
#[derive(Deserialize, ToSchema)]
struct NodeJobDone {
    /// An HTTP status: 200, or why not.
    status: u16,
    /// The result, or `{"error": "..."}`.
    #[schema(value_type = Object)]
    body: serde_json::Value,
}

/// For nodes (node token): the next change to make to what an app stores.
/// Waits up to `wait` seconds for one. Each is handed out once.
#[utoipa::path(get, path = "/node/work", tag = "nodes", security(("node_token" = [])), params(Ask),
    responses((status = 200, description = "OK", body = NodeJob), (status = 204, description = "Nothing to do"),
        (status = 401, description = "Not a node token", body = ErrorBody)))]
async fn node_work(node: AuthNode, State(s): State<AppState>, Query(q): Query<Ask>) -> Response {
    let wait = Duration::from_secs(q.wait.unwrap_or(25).min(50));
    tokio::select! {
        job = s.work.next(&node.node.name, &q.node, wait) => job.map_or_else(|| StatusCode::NO_CONTENT.into_response(), |j| Json(j).into_response()),
        _ = s.apps.changes().stopped() => StatusCode::NO_CONTENT.into_response(),
    }
}

/// For nodes (node token): how a change it was handed went.
#[utoipa::path(post, path = "/node/work/{id}", tag = "nodes", security(("node_token" = [])), params(("id" = String, Path)),
    request_body = NodeJobDone,
    responses((status = 204, description = "Told to whoever asked"), (status = 401, description = "Not a node token", body = ErrorBody),
        (status = 404, description = "Nobody waits for it any more")))]
async fn node_work_done(node: AuthNode, State(s): State<AppState>, Path(id): Path<String>, Json(d): Json<NodeJobDone>) -> StatusCode {
    match s.work.done(&node.node.name, &id, Done { status: d.status, body: d.body }) {
        true => StatusCode::NO_CONTENT,
        false => StatusCode::NOT_FOUND,
    }
}
