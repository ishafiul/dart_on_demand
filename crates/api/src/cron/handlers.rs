use axum::extract::{Path, State};
use axum::Json;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::model::AppCronJob;
use crate::auth::scope::Scope;
use crate::auth::AuthUser;
use crate::error::{ApiResult, ErrorBody};
use crate::state::AppState;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(list_cron_jobs))
}

/// An app's cron jobs: when each runs next, and how its last run went.
#[utoipa::path(get, path = "/apps/{name}/cron", tag = "cron", security(("token" = [])),
    params(("name" = String, Path)),
    responses((status = 200, description = "OK", body = Vec<AppCronJob>), (status = 404, description = "Not found", body = ErrorBody)))]
async fn list_cron_jobs(me: AuthUser, State(s): State<AppState>, Path(name): Path<String>) -> ApiResult<Json<Vec<AppCronJob>>> {
    me.require(Scope::AppsRead)?;
    let name = s.apps.access(&me, &name).await?.0.name;
    Ok(Json(s.cron.jobs(&name).await?))
}
