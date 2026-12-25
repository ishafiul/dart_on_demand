use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use store::work::{CronEdit, Task};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::model::{AppCronJob, ChangeCronJob, CronLastRun};
use crate::auth::scope::Scope;
use crate::auth::AuthUser;
use crate::error::{ApiResult, ErrorBody};
use crate::state::AppState;
use crate::work::{change, Change};

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(list_cron_jobs)).routes(routes!(change_cron_job)).routes(routes!(run_cron_job)).routes(routes!(cron_runs))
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

/// The last 20 runs of a job, the newest first. A run that was tried again
/// is there once per try.
#[utoipa::path(get, path = "/apps/{name}/cron/{job}/runs", tag = "cron", security(("token" = [])),
    params(("name" = String, Path), ("job" = String, Path)),
    responses((status = 200, description = "OK", body = Vec<CronLastRun>), (status = 404, description = "Not found", body = ErrorBody)))]
async fn cron_runs(me: AuthUser, State(s): State<AppState>, Path((name, job)): Path<(String, String)>) -> ApiResult<Json<Vec<CronLastRun>>> {
    me.require(Scope::AppsRead)?;
    let name = s.apps.access(&me, &name).await?.0.name;
    Ok(Json(s.cron.runs(&name, &job).await?))
}

async fn edit(s: &AppState, me: &AuthUser, name: &str, job: String, action: &'static str, edit: CronEdit, said: &str) -> ApiResult<()> {
    me.require(Scope::DataWrite)?;
    let (app, team) = s.apps.access(me, name).await?;
    let owner = s.cron.owner(&app.name, &job).await?;
    let what = Change { action, on: job.clone() };
    change(s, me, (&app, &team), owner.as_deref(), what, Task::CronEdit { job, edit }, |_| said.into()).await?;
    Ok(())
}

/// Pause a job, or resume it. A run that is going on is left to end; one
/// that waits to be tried again is dropped. Deploys leave it paused.
#[utoipa::path(patch, path = "/apps/{name}/cron/{job}", tag = "cron", security(("token" = [])),
    params(("name" = String, Path), ("job" = String, Path)), request_body = ChangeCronJob,
    responses((status = 204, description = "Done, no content"), (status = 404, description = "Not found", body = ErrorBody),
        (status = 503, description = "No node can do it now", body = ErrorBody)))]
async fn change_cron_job(
    me: AuthUser,
    State(s): State<AppState>,
    Path((name, job)): Path<(String, String)>,
    Json(req): Json<ChangeCronJob>,
) -> ApiResult<StatusCode> {
    match req.paused {
        true => edit(&s, &me, &name, job, "data.cron.pause", CronEdit::Pause, "paused").await?,
        false => edit(&s, &me, &name, job, "data.cron.resume", CronEdit::Resume, "resumed").await?,
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Start a run of a job now, paused or not. If a failed run waits to be
/// tried again, this is its next try. The answer doesn't wait for its end.
#[utoipa::path(post, path = "/apps/{name}/cron/{job}/run", tag = "cron", security(("token" = [])),
    params(("name" = String, Path), ("job" = String, Path)),
    responses((status = 204, description = "Started, no content"), (status = 404, description = "Not found", body = ErrorBody),
        (status = 409, description = "It is running", body = ErrorBody), (status = 503, description = "No node can do it now", body = ErrorBody)))]
async fn run_cron_job(me: AuthUser, State(s): State<AppState>, Path((name, job)): Path<(String, String)>) -> ApiResult<StatusCode> {
    edit(&s, &me, &name, job, "data.cron.run", CronEdit::Run, "started by hand").await?;
    Ok(StatusCode::NO_CONTENT)
}
