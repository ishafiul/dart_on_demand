use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::model::{DeployPreview, PreviewDeployed, PreviewDto};
use crate::apps::model::DeployResult;
use crate::auth::scope::Scope;
use crate::auth::AuthUser;
use crate::error::{ApiResult, ErrorBody};
use crate::state::AppState;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(list_previews, deploy_preview)).routes(routes!(delete_preview)).routes(routes!(promote_preview))
}

/// An app's previews, by name.
#[utoipa::path(get, path = "/apps/{name}/previews", tag = "previews", security(("token" = [])), params(("name" = String, Path)),
    responses((status = 200, description = "OK", body = Vec<PreviewDto>), (status = 404, description = "Not found", body = ErrorBody)))]
async fn list_previews(me: AuthUser, State(s): State<AppState>, Path(name): Path<String>) -> ApiResult<Json<Vec<PreviewDto>>> {
    me.require(Scope::AppsRead)?;
    Ok(Json(s.previews.list(&me, &name).await?))
}

/// Deploy a version of an app at an address of its own, to try it. The app
/// itself stays as it is.
#[utoipa::path(post, path = "/apps/{name}/previews", tag = "previews", security(("token" = [])), params(("name" = String, Path)), request_body = DeployPreview,
    responses((status = 201, description = "Created", body = PreviewDeployed), (status = 400, description = "The request is invalid", body = ErrorBody),
        (status = 404, description = "Not found", body = ErrorBody), (status = 409, description = "Conflicts with the current state", body = ErrorBody)))]
async fn deploy_preview(
    me: AuthUser,
    State(s): State<AppState>,
    Path(name): Path<String>,
    Json(req): Json<DeployPreview>,
) -> ApiResult<(StatusCode, Json<PreviewDeployed>)> {
    me.require_for_previews(Scope::AppsDeploy)?;
    Ok((StatusCode::CREATED, Json(s.previews.deploy(&me, &name, req).await?)))
}

/// Delete a preview, with all it stored.
#[utoipa::path(delete, path = "/apps/{name}/previews/{preview}", tag = "previews", security(("token" = [])),
    params(("name" = String, Path), ("preview" = String, Path)),
    responses((status = 204, description = "Deleted"), (status = 404, description = "Not found", body = ErrorBody)))]
async fn delete_preview(me: AuthUser, State(s): State<AppState>, Path((name, preview)): Path<(String, String)>) -> ApiResult<StatusCode> {
    me.require_for_previews(Scope::AppsDeploy)?;
    s.previews.delete(&me, &name, &preview).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Make what a preview runs the app's live version, without building it
/// again. The app keeps its own secrets and data; the preview stays.
#[utoipa::path(post, path = "/apps/{name}/previews/{preview}/promote", tag = "previews", security(("token" = [])),
    params(("name" = String, Path), ("preview" = String, Path)),
    responses((status = 200, description = "OK", body = DeployResult), (status = 404, description = "Not found", body = ErrorBody),
        (status = 409, description = "The preview isn't live", body = ErrorBody)))]
async fn promote_preview(
    me: AuthUser,
    State(s): State<AppState>,
    Path((name, preview)): Path<(String, String)>,
) -> ApiResult<Json<DeployResult>> {
    me.require(Scope::AppsDeploy)?;
    Ok(Json(s.previews.promote(&me, &name, &preview).await?))
}
