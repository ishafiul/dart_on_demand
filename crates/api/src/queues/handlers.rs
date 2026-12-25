use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::Json;
use serde_json::Value;
use store::work::{QueueEdit, Task, Which};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::model::{ChangeQueue, MessagesChanged, MessagesQuery, QueueMessagePage, QueuesOverview, SendMessage, SentMessage, WhichMessages};
use crate::auth::scope::Scope;
use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult, ErrorBody};
use crate::kv::now_ms;
use crate::state::AppState;
use crate::work::{change, Change};

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(queues_overview))
        .routes(routes!(change_queue))
        .routes(routes!(queue_messages, send_message))
        .routes(routes!(retry_messages))
        .routes(routes!(delete_messages))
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

/// A page of the messages waiting in a queue.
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

/// Has the node with the queue change it; how many messages it changed.
async fn edit(s: &AppState, me: &AuthUser, name: &str, id: String, action: &'static str, edit: QueueEdit, detail: fn(u64) -> String) -> ApiResult<u64> {
    me.require(Scope::DataWrite)?;
    let (app, team) = s.apps.access(me, name).await?;
    let (queue, owner) = s.queues.owner(&app.name, &id).await?;
    let what = Change { action, on: queue.unwrap_or_else(|| "a queue that isn't in its settings".into()) };
    let changed = |v: &Value| v["changed"].as_u64().unwrap_or(0);
    let task = Task::QueueEdit { queue: id, edit };
    Ok(changed(&change(s, me, (&app, &team), owner.as_deref(), what, task, |v| detail(changed(v))).await?))
}

fn counted(n: u64) -> String {
    format!("{n} message{}", if n == 1 { "" } else { "s" })
}

/// Pause a queue, or resume it. While it is paused, the app can send to it
/// and is handed nothing. Batches it is handling go on.
#[utoipa::path(patch, path = "/apps/{name}/queues/{id}", tag = "queues", security(("token" = [])),
    params(("name" = String, Path), ("id" = String, Path, description = "The queue's `id`")), request_body = ChangeQueue,
    responses((status = 204, description = "Done, no content"), (status = 404, description = "Not found", body = ErrorBody), (status = 503, description = "No node can do it now", body = ErrorBody)))]
async fn change_queue(
    me: AuthUser,
    State(s): State<AppState>,
    Path((name, id)): Path<(String, String)>,
    Json(req): Json<ChangeQueue>,
) -> ApiResult<StatusCode> {
    let (action, how) = if req.paused { ("data.queue.pause", QueueEdit::Pause) } else { ("data.queue.resume", QueueEdit::Resume) };
    let detail = if req.paused { |_| "paused".into() } else { |_| "resumed".into() };
    edit(&s, &me, &name, id, action, how, detail).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Send a message to a queue, as the app would. It counts as one of the
/// app's for the month.
#[utoipa::path(post, path = "/apps/{name}/queues/{id}/messages", tag = "queues", security(("token" = [])),
    params(("name" = String, Path), ("id" = String, Path, description = "The queue's `id`")), request_body = SendMessage,
    responses((status = 201, description = "Sent", body = SentMessage), (status = 400, description = "Not JSON", body = ErrorBody),
        (status = 409, description = "The live version doesn't have this queue", body = ErrorBody),
        (status = 413, description = "Over 128 KB", body = ErrorBody),
        (status = 429, description = "The month's messages are used up", body = ErrorBody),
        (status = 404, description = "Not found", body = ErrorBody), (status = 503, description = "No node can do it now", body = ErrorBody)))]
async fn send_message(
    me: AuthUser,
    State(s): State<AppState>,
    Path((name, id)): Path<(String, String)>,
    Json(req): Json<SendMessage>,
) -> ApiResult<(StatusCode, Json<SentMessage>)> {
    me.require(Scope::DataWrite)?;
    let (app, team) = s.apps.access(&me, &name).await?;
    let (queue, owner) = s.queues.owner(&app.name, &id).await?;
    let queue = queue.ok_or_else(|| ApiError::Conflict("this queue isn't in the live version's settings, so nothing would handle it".into()))?;
    if let Err(e) = serde_json::from_str::<serde::de::IgnoredAny>(&req.body) {
        return Err(ApiError::BadRequest(format!("the message isn't JSON: {e}. Text goes in quotes: \"hello\"")));
    }
    let what = Change { action: "data.queue.send", on: queue.clone() };
    let task = Task::QueueSend { queue, body: req.body, delay: req.delay };
    let v = change(&s, &me, (&app, &team), owner.as_deref(), what, task, |_| "1 message sent".into()).await?;
    Ok((StatusCode::CREATED, Json(SentMessage { id: v["ids"][0].as_str().unwrap_or_default().into() })))
}

/// Some by id (`all`: every one there is now).
fn which(w: WhichMessages) -> ApiResult<Which> {
    match (w.all, w.ids.len()) {
        (true, 0) => Ok(Which { ids: vec![], sent_until: Some(now_ms()) }),
        (false, 1..=500) => Ok(Which { ids: w.ids, sent_until: None }),
        _ => Err(ApiError::BadRequest("give 1 to 500 ids, or all".into())),
    }
}

/// Try messages again now. A dead letter goes back to the queue it comes
/// from, as a new message that doesn't count for the month; `all` means
/// every dead letter. Those the app is handling right now are left alone.
#[utoipa::path(post, path = "/apps/{name}/queues/{id}/retry", tag = "queues", security(("token" = [])),
    params(("name" = String, Path), ("id" = String, Path, description = "The queue's `id`")), request_body = WhichMessages,
    responses((status = 200, description = "OK", body = MessagesChanged), (status = 400, description = "No ids", body = ErrorBody),
        (status = 409, description = "The queue they come from is gone", body = ErrorBody), (status = 404, description = "Not found", body = ErrorBody), (status = 503, description = "No node can do it now", body = ErrorBody)))]
async fn retry_messages(
    me: AuthUser,
    State(s): State<AppState>,
    Path((name, id)): Path<(String, String)>,
    Json(req): Json<WhichMessages>,
) -> ApiResult<Json<MessagesChanged>> {
    let detail = |n| format!("{} to be tried again", counted(n));
    let changed = edit(&s, &me, &name, id, "data.queue.retry", QueueEdit::Retry(which(req)?), detail).await?;
    Ok(Json(MessagesChanged { changed }))
}

/// Delete messages for good; `all` empties the queue. Those the app is
/// handling right now are left alone.
#[utoipa::path(post, path = "/apps/{name}/queues/{id}/delete", tag = "queues", security(("token" = [])),
    params(("name" = String, Path), ("id" = String, Path, description = "The queue's `id`")), request_body = WhichMessages,
    responses((status = 200, description = "OK", body = MessagesChanged), (status = 400, description = "No ids", body = ErrorBody), (status = 404, description = "Not found", body = ErrorBody), (status = 503, description = "No node can do it now", body = ErrorBody)))]
async fn delete_messages(
    me: AuthUser,
    State(s): State<AppState>,
    Path((name, id)): Path<(String, String)>,
    Json(req): Json<WhichMessages>,
) -> ApiResult<Json<MessagesChanged>> {
    let detail = |n| format!("{} deleted", counted(n));
    let changed = edit(&s, &me, &name, id, "data.queue.delete", QueueEdit::Delete(which(req)?), detail).await?;
    Ok(Json(MessagesChanged { changed }))
}
