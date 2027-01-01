use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::Json;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::model::{
    AppDto, AssetsDto, BuildDto, BuildQuery, ChangeApp, DeployRequest, DeployResult, EventDto, LibsDto, RestartResult, RollbackRequest,
    RollbackResult, VersionDto,
};
use crate::auth::scope::Scope;
use crate::auth::AuthUser;
use crate::error::{ApiResult, ErrorBody};
use crate::state::AppState;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list_apps))
        .routes(routes!(get_app, change_app, delete_app))
        .routes(routes!(list_versions))
        .routes(routes!(delete_version))
        .routes(routes!(deploy))
        .routes(routes!(rollback))
        .routes(routes!(restart))
        .routes(routes!(remove))
        .routes(routes!(erase_data))
        .routes(routes!(list_events))
        .routes(routes!(get_build, upload_build))
        .routes(routes!(get_assets, upload_assets))
        .routes(routes!(get_libs, upload_libs))
}

/// Your teams' apps, with what's live.
#[utoipa::path(get, path = "/apps", tag = "apps", security(("token" = [])),
    responses((status = 200, description = "OK", body = Vec<AppDto>), (status = 401, description = "Not signed in, or the token is invalid", body = ErrorBody)))]
async fn list_apps(me: AuthUser, State(s): State<AppState>) -> ApiResult<Json<Vec<AppDto>>> {
    me.require(Scope::AppsRead)?;
    let mut apps = s.apps.list(&me).await?;
    for a in &mut apps {
        a.runtime = Some(s.live.summary(&a.name));
    }
    Ok(Json(apps))
}

#[utoipa::path(get, path = "/apps/{name}", tag = "apps", security(("token" = [])),
    params(("name" = String, Path)),
    responses((status = 200, description = "OK", body = AppDto), (status = 404, description = "Not found", body = ErrorBody)))]
async fn get_app(me: AuthUser, State(s): State<AppState>, Path(name): Path<String>) -> ApiResult<Json<AppDto>> {
    me.require(Scope::AppsRead)?;
    let mut app = s.apps.get(&me, &name).await?;
    app.runtime = Some(s.live.summary(&app.name));
    Ok(Json(app))
}

/// An app's versions, newest first.
#[utoipa::path(get, path = "/apps/{name}/versions", tag = "apps", security(("token" = [])),
    params(("name" = String, Path)),
    responses((status = 200, description = "OK", body = Vec<VersionDto>), (status = 404, description = "Not found", body = ErrorBody)))]
async fn list_versions(me: AuthUser, State(s): State<AppState>, Path(name): Path<String>) -> ApiResult<Json<Vec<VersionDto>>> {
    me.require(Scope::AppsRead)?;
    Ok(Json(s.apps.versions(&me, &name).await?))
}

/// Make an uploaded build live. Nodes switch to it within a poll, after
/// requests in progress finish.
#[utoipa::path(post, path = "/apps/{name}/deploys", tag = "apps", security(("token" = [])),
    params(("name" = String, Path)), request_body = DeployRequest,
    responses((status = 201, description = "Created", body = DeployResult), (status = 400, description = "The request is invalid", body = ErrorBody), (status = 404, description = "Not found", body = ErrorBody),
        (status = 409, description = "Conflicts with the current state, or the version didn't pass its check", body = ErrorBody),
        (status = 503, description = "No node could check it", body = ErrorBody)))]
async fn deploy(
    me: AuthUser,
    State(s): State<AppState>,
    Path(name): Path<String>,
    Json(req): Json<DeployRequest>,
) -> ApiResult<(StatusCode, Json<DeployResult>)> {
    me.require(Scope::AppsDeploy)?;
    Ok((StatusCode::CREATED, Json(s.apps.deploy(&me, &name, req).await?)))
}

/// Make an earlier version live again.
#[utoipa::path(post, path = "/apps/{name}/rollback", tag = "apps", security(("token" = [])),
    params(("name" = String, Path)), request_body = RollbackRequest,
    responses((status = 200, description = "OK", body = RollbackResult), (status = 404, description = "Not found", body = ErrorBody), (status = 409, description = "Conflicts with the current state", body = ErrorBody)))]
async fn rollback(
    me: AuthUser,
    State(s): State<AppState>,
    Path(name): Path<String>,
    req: Option<Json<RollbackRequest>>,
) -> ApiResult<Json<RollbackResult>> {
    me.require(Scope::AppsDeploy)?;
    let version = req.and_then(|Json(r)| r.version);
    Ok(Json(s.apps.rollback(&me, &name, version).await?))
}

/// Start the app again: a new process takes over, and the one before first
/// finishes its requests. One that isn't running starts with its next
/// request anyway.
#[utoipa::path(post, path = "/apps/{name}/restart", tag = "apps", security(("token" = [])),
    params(("name" = String, Path)),
    responses((status = 200, description = "OK", body = RestartResult), (status = 404, description = "Not found", body = ErrorBody), (status = 409, description = "The app is offline, or a static site", body = ErrorBody)))]
async fn restart(me: AuthUser, State(s): State<AppState>, Path(name): Path<String>) -> ApiResult<Json<RestartResult>> {
    me.require(Scope::AppsDeploy)?;
    let (app, live) = s.apps.restart(&me, &name).await?;
    let running = matches!(s.live.summary(&app.name).state.as_str(), "serving" | "idle");
    Ok(Json(RestartResult { app: app.name, version: live.version, running }))
}

/// Delete everything an offline app stored: its KV stores, durable objects
/// and queues. This can't be undone.
#[utoipa::path(delete, path = "/apps/{name}/data", tag = "apps", security(("token" = [])),
    params(("name" = String, Path)),
    responses((status = 204, description = "Done, no content"), (status = 404, description = "Not found", body = ErrorBody), (status = 409, description = "The app is live", body = ErrorBody)))]
async fn erase_data(me: AuthUser, State(s): State<AppState>, Path(name): Path<String>) -> ApiResult<StatusCode> {
    me.require(Scope::AppsDeploy)?;
    s.apps.erase(&me, &name).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Delete a version that isn't live, by its id or the start of it.
#[utoipa::path(delete, path = "/apps/{name}/versions/{version}", tag = "apps", security(("token" = [])),
    params(("name" = String, Path), ("version" = String, Path)),
    responses((status = 204, description = "Done, no content"), (status = 404, description = "Not found", body = ErrorBody), (status = 409, description = "The version is live", body = ErrorBody)))]
async fn delete_version(
    me: AuthUser,
    State(s): State<AppState>,
    Path((name, version)): Path<(String, String)>,
) -> ApiResult<StatusCode> {
    me.require(Scope::AppsDeploy)?;
    s.apps.delete_version(&me, &name, &version).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Delete an offline app for good: its versions, secrets, logs and
/// everything it stored. For an owner of its team. This can't be undone.
#[utoipa::path(delete, path = "/apps/{name}", tag = "apps", security(("token" = [])),
    params(("name" = String, Path)),
    responses((status = 204, description = "Done, no content"), (status = 403, description = "Not an owner of the team", body = ErrorBody), (status = 404, description = "Not found", body = ErrorBody), (status = 409, description = "The app is live", body = ErrorBody)))]
async fn delete_app(me: AuthUser, State(s): State<AppState>, Path(name): Path<String>) -> ApiResult<StatusCode> {
    me.require(Scope::AppsDeploy)?;
    s.apps.delete(&me, &name).await?;
    s.app_domains.deleted().await;
    Ok(StatusCode::NO_CONTENT)
}

/// Rename an app, or move it to another of your teams (owners of its team
/// only). Its id, address, versions, secrets and data stay.
#[utoipa::path(patch, path = "/apps/{name}", tag = "apps", security(("token" = [])),
    params(("name" = String, Path)), request_body = ChangeApp,
    responses((status = 200, description = "OK", body = AppDto), (status = 400, description = "The request is invalid", body = ErrorBody), (status = 403, description = "Not an owner of the team", body = ErrorBody),
        (status = 404, description = "Not found", body = ErrorBody), (status = 409, description = "The team has an app of that name, or no room for this one", body = ErrorBody)))]
async fn change_app(
    me: AuthUser,
    State(s): State<AppState>,
    Path(name): Path<String>,
    Json(req): Json<ChangeApp>,
) -> ApiResult<Json<AppDto>> {
    me.require(Scope::AppsDeploy)?;
    if req.team.is_some() {
        me.require(Scope::TeamsWrite)?;
    }
    let mut app = s.apps.change(&me, &name, req).await?;
    app.runtime = Some(s.live.summary(&app.name));
    Ok(Json(app))
}

/// Take an app offline. It keeps its name, versions and stored data: roll
/// back to bring it back.
#[utoipa::path(delete, path = "/apps/{name}/live", tag = "apps", security(("token" = [])),
    params(("name" = String, Path)),
    responses((status = 204, description = "Done, no content"), (status = 404, description = "Not found", body = ErrorBody), (status = 409, description = "Conflicts with the current state", body = ErrorBody)))]
async fn remove(me: AuthUser, State(s): State<AppState>, Path(name): Path<String>) -> ApiResult<StatusCode> {
    me.require(Scope::AppsDeploy)?;
    s.apps.remove(&me, &name).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Who deployed, rolled back or removed the app, newest first.
#[utoipa::path(get, path = "/apps/{name}/events", tag = "apps", security(("token" = [])),
    params(("name" = String, Path)),
    responses((status = 200, description = "OK", body = Vec<EventDto>), (status = 404, description = "Not found", body = ErrorBody)))]
async fn list_events(me: AuthUser, State(s): State<AppState>, Path(name): Path<String>) -> ApiResult<Json<Vec<EventDto>>> {
    me.require(Scope::AppsRead)?;
    Ok(Json(s.apps.events(&me, &name).await?))
}

/// Whether the team already uploaded this build (so it can be skipped).
#[utoipa::path(get, path = "/teams/{team}/builds/{sha256}", tag = "builds", security(("token" = [])),
    params(("team" = String, Path), ("sha256" = String, Path)),
    responses((status = 200, description = "OK", body = BuildDto), (status = 404, description = "Not found", body = ErrorBody)))]
async fn get_build(
    me: AuthUser,
    State(s): State<AppState>,
    Path((team, sha)): Path<(String, String)>,
) -> ApiResult<Json<BuildDto>> {
    me.require(Scope::AppsRead)?;
    Ok(Json(s.apps.build(&me, &team, &sha).await?))
}

/// Upload a build (the `.aot` file) under its sha256. The server checks
/// the hash, size and format before storing it.
#[utoipa::path(put, path = "/teams/{team}/builds/{sha256}", tag = "builds", security(("token" = [])),
    params(("team" = String, Path), ("sha256" = String, Path), BuildQuery),
    request_body(content = Vec<u8>, content_type = "application/octet-stream"),
    responses((status = 200, description = "OK", body = BuildDto), (status = 400, description = "The request is invalid", body = ErrorBody), (status = 413, description = "Too large", body = ErrorBody)))]
async fn upload_build(
    me: AuthUser,
    State(s): State<AppState>,
    Path((team, sha)): Path<(String, String)>,
    Query(q): Query<BuildQuery>,
    body: Body,
) -> ApiResult<Json<BuildDto>> {
    me.require_for_previews(Scope::AppsDeploy)?;
    Ok(Json(s.apps.upload(&me, &team, &sha, q, body).await?))
}

/// Whether the team already uploaded this bundle of static files.
#[utoipa::path(get, path = "/teams/{team}/assets/{sha256}", tag = "builds", security(("token" = [])),
    params(("team" = String, Path), ("sha256" = String, Path)),
    responses((status = 200, description = "OK", body = AssetsDto), (status = 404, description = "Not found", body = ErrorBody)))]
async fn get_assets(
    me: AuthUser,
    State(s): State<AppState>,
    Path((team, sha)): Path<(String, String)>,
) -> ApiResult<Json<AssetsDto>> {
    me.require(Scope::AppsRead)?;
    Ok(Json(s.apps.assets(&me, &team, &sha).await?))
}

/// Upload an app's static files: a tar that `dod deploy` packs from its
/// `assets` folder, under its sha256. The server checks the hash, the size
/// and every file in it before storing it.
#[utoipa::path(put, path = "/teams/{team}/assets/{sha256}", tag = "builds", security(("token" = [])),
    params(("team" = String, Path), ("sha256" = String, Path)),
    request_body(content = Vec<u8>, content_type = "application/x-tar"),
    responses((status = 200, description = "OK", body = AssetsDto), (status = 400, description = "The request is invalid", body = ErrorBody), (status = 413, description = "Too large", body = ErrorBody)))]
async fn upload_assets(
    me: AuthUser,
    State(s): State<AppState>,
    Path((team, sha)): Path<(String, String)>,
    body: Body,
) -> ApiResult<Json<AssetsDto>> {
    me.require_for_previews(Scope::AppsDeploy)?;
    Ok(Json(s.apps.upload_assets(&me, &team, &sha, body).await?))
}

/// Whether the team already uploaded this bundle of native libraries.
#[utoipa::path(get, path = "/teams/{team}/libs/{sha256}", tag = "builds", security(("token" = [])),
    params(("team" = String, Path), ("sha256" = String, Path)),
    responses((status = 200, description = "OK", body = LibsDto), (status = 404, description = "Not found", body = ErrorBody)))]
async fn get_libs(
    me: AuthUser,
    State(s): State<AppState>,
    Path((team, sha)): Path<(String, String)>,
) -> ApiResult<Json<LibsDto>> {
    me.require(Scope::AppsRead)?;
    Ok(Json(s.apps.libs(&me, &team, &sha).await?))
}

/// Upload a build's native libraries: a tar of what its packages' build
/// hooks made (`dod deploy` packs it), under its sha256. The server checks
/// the hash, the size and every file in it before storing it.
#[utoipa::path(put, path = "/teams/{team}/libs/{sha256}", tag = "builds", security(("token" = [])),
    params(("team" = String, Path), ("sha256" = String, Path)),
    request_body(content = Vec<u8>, content_type = "application/x-tar"),
    responses((status = 200, description = "OK", body = LibsDto), (status = 400, description = "The request is invalid", body = ErrorBody), (status = 413, description = "Too large", body = ErrorBody)))]
async fn upload_libs(
    me: AuthUser,
    State(s): State<AppState>,
    Path((team, sha)): Path<(String, String)>,
    body: Body,
) -> ApiResult<Json<LibsDto>> {
    me.require_for_previews(Scope::AppsDeploy)?;
    Ok(Json(s.apps.upload_libs(&me, &team, &sha, body).await?))
}
