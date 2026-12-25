use axum::extract::{Path, Query, State};
use axum::Json;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::model::{MessagesQuery, QueueMessagePage, QueuesOverview};
use crate::auth::scope::Scope;
use crate::auth::AuthUser;
use crate::error::{ApiResult, ErrorBody};
use crate::state::AppState;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(queues_overview)).routes(routes!(queue_messages))
}

/// An app's queues, and the messages it sent this month against its limit.
#[utoipa::path(get, path = "/apps/{name}/queues", tag = "queues", security(("token" = [])),
    params(("name" = String, Path)),
    responses((status = 200, description = "OK", body = QueuesOverview), (status = 404, description = "Not found", body = ErrorBody)))]
async fn queues_overview(me: AuthUser, State(s): State<AppState>, Path(name): Path<String>) -> ApiResult<Json<QueuesOverview>> {
    me.require(Scope::AppsRead)?;
    let name = s.apps.access(&me, &name).await?.0.name;
    Ok(Json(s.queues.overview(&name, s.live.queue_limit()).await?))
}

/// A page of the messages waiting in a queue. They are shown, never changed,
/// from here.
#[utoipa::path(get, path = "/apps/{name}/queues/{id}/messages", tag = "queues", security(("token" = [])),
    params(("name" = String, Path), ("id" = String, Path, description = "The queue's `id`"), MessagesQuery),
    responses((status = 200, description = "OK", body = QueueMessagePage), (status = 404, description = "Not found", body = ErrorBody)))]
async fn queue_messages(
    me: AuthUser,
    State(s): State<AppState>,
    Path((name, id)): Path<(String, String)>,
    Query(q): Query<MessagesQuery>,
) -> ApiResult<Json<QueueMessagePage>> {
    me.require(Scope::DataRead)?;
    let name = s.apps.access(&me, &name).await?.0.name;
    Ok(Json(s.queues.messages(&name, &id, q).await?))
}
