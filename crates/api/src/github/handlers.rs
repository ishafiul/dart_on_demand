use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::get;
use axum::{Json, Router};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::model::{
    AppGithub, Back, ChangeRepo, ConnectRepo, GithubManifest, GithubRepoDto, GithubSignIn, GithubSignInAt, GithubStatus, ImportRepo,
    ImportedApp, NewGithubApp, RunIdentity, RunToken, WorkflowPullRequest,
};
use super::service::Failed;
use crate::auth::scope::Scope;
use crate::auth::AuthUser;
use crate::error::{ApiResult, ErrorBody};
use crate::login::session::{self, MaybeSession};
use crate::login::{safe_next, with_cookie};
use crate::state::AppState;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(github_status))
        .routes(routes!(make_github_app, remove_github_app))
        .routes(routes!(github_sign_in))
        .routes(routes!(list_github_repos))
        .routes(routes!(import_github_repo))
        .routes(routes!(github_run_token))
        .routes(routes!(app_github, connect_github, change_github, disconnect_github))
        .routes(routes!(open_github_pull_request))
}

/// Where GitHub sends the browser back to.
pub fn web_router() -> Router<AppState> {
    Router::new()
        .route("/oauth/github-app/made", get(made))
        .route("/oauth/github-app/back", get(back))
        .route("/oauth/github-app/installed", get(installed))
}

/// This server's GitHub App, and whether you're signed in with GitHub.
#[utoipa::path(get, path = "/github", tag = "github", security(("token" = [])),
    responses((status = 200, description = "OK", body = GithubStatus), (status = 401, description = "Not signed in, or the token is invalid", body = ErrorBody)))]
async fn github_status(me: AuthUser, State(s): State<AppState>) -> ApiResult<Json<GithubStatus>> {
    Ok(Json(s.github.status(&me).await?))
}

/// Make this server's GitHub App (admins only): post the answer's `manifest`
/// to its `url` from the browser, and GitHub sends it back here.
#[utoipa::path(post, path = "/github/app", tag = "github", security(("token" = [])), request_body = NewGithubApp,
    responses((status = 200, description = "OK", body = GithubManifest), (status = 400, description = "The request is invalid", body = ErrorBody),
        (status = 403, description = "Not an admin", body = ErrorBody), (status = 409, description = "There is one already", body = ErrorBody)))]
async fn make_github_app(me: AuthUser, State(s): State<AppState>, Json(req): Json<NewGithubApp>) -> ApiResult<Response> {
    let (manifest, state) = s.github.make(&me, req.organization.as_deref(), safe_next(&req.next)).await?;
    Ok(with_cookie(Json(manifest).into_response(), session::set_github(&state, s.login.secure_cookies())))
}

/// Forget this server's GitHub App (admins only). Delete it on GitHub too.
#[utoipa::path(delete, path = "/github/app", tag = "github", security(("token" = [])),
    responses((status = 204, description = "Done, no content"), (status = 403, description = "Not an admin", body = ErrorBody), (status = 409, description = "There is none", body = ErrorBody)))]
async fn remove_github_app(me: AuthUser, State(s): State<AppState>) -> ApiResult<StatusCode> {
    s.github.forget(&me).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Sign in with GitHub, to choose a repository: send the browser to the
/// answer's `url`.
#[utoipa::path(post, path = "/github/sign-in", tag = "github", security(("token" = [])), request_body = GithubSignIn,
    responses((status = 200, description = "OK", body = GithubSignInAt), (status = 403, description = "The token is narrower than signing in", body = ErrorBody),
        (status = 409, description = "This server has no GitHub App yet", body = ErrorBody)))]
async fn github_sign_in(me: AuthUser, State(s): State<AppState>, Json(req): Json<GithubSignIn>) -> ApiResult<Response> {
    let (url, state) = s.github.sign_in(&me, safe_next(&req.next)).await?;
    Ok(with_cookie(Json(GithubSignInAt { url }).into_response(), session::set_github(&state, s.login.secure_cookies())))
}

/// The repositories you can push to, that the GitHub App can reach.
#[utoipa::path(get, path = "/github/repos", tag = "github", security(("token" = [])),
    responses((status = 200, description = "OK", body = Vec<GithubRepoDto>), (status = 409, description = "Sign in with GitHub first", body = ErrorBody),
        (status = 503, description = "GitHub can't be reached", body = ErrorBody)))]
async fn list_github_repos(me: AuthUser, State(s): State<AppState>) -> ApiResult<Json<Vec<GithubRepoDto>>> {
    Ok(Json(s.github.repos(&me).await?))
}

/// Make a new app that is deployed from a repository.
#[utoipa::path(post, path = "/github/apps", tag = "github", security(("token" = [])), request_body = ImportRepo,
    responses((status = 201, description = "Created", body = ImportedApp), (status = 400, description = "The request is invalid", body = ErrorBody),
        (status = 403, description = "You can't push to the repository", body = ErrorBody), (status = 409, description = "The team has an app of that name, or no room for one", body = ErrorBody)))]
async fn import_github_repo(me: AuthUser, State(s): State<AppState>, Json(req): Json<ImportRepo>) -> ApiResult<(StatusCode, Json<ImportedApp>)> {
    me.require(Scope::AppsDeploy)?;
    Ok((StatusCode::CREATED, Json(s.github.import(&me, req).await?)))
}

/// For GitHub Actions: trade a run's identity (OpenID Connect) for a token
/// for the app its repository is connected to. It ends after an hour.
#[utoipa::path(post, path = "/github/token", tag = "github", request_body = RunIdentity,
    responses((status = 200, description = "OK", body = RunToken), (status = 403, description = "The run may not deploy", body = ErrorBody),
        (status = 409, description = "The repository has several apps, or the GitHub App can't reach it", body = ErrorBody),
        (status = 503, description = "GitHub can't be reached", body = ErrorBody)))]
async fn github_run_token(State(s): State<AppState>, Json(req): Json<RunIdentity>) -> ApiResult<Json<RunToken>> {
    Ok(Json(s.github.run_token(req).await?))
}

/// The repository an app is deployed from.
#[utoipa::path(get, path = "/apps/{name}/github", tag = "github", security(("token" = [])), params(("name" = String, Path)),
    responses((status = 200, description = "OK", body = AppGithub), (status = 404, description = "Not found", body = ErrorBody)))]
async fn app_github(me: AuthUser, State(s): State<AppState>, Path(name): Path<String>) -> ApiResult<Json<AppGithub>> {
    me.require(Scope::AppsRead)?;
    Ok(Json(s.github.get(&me, &name).await?))
}

/// Deploy an app from a repository from now on. Takes signing in with
/// GitHub as someone who can push to it.
#[utoipa::path(put, path = "/apps/{name}/github", tag = "github", security(("token" = [])), params(("name" = String, Path)), request_body = ConnectRepo,
    responses((status = 200, description = "OK", body = AppGithub), (status = 400, description = "The request is invalid", body = ErrorBody),
        (status = 403, description = "You can't push to the repository", body = ErrorBody), (status = 404, description = "Not found", body = ErrorBody),
        (status = 409, description = "Sign in with GitHub first, or the GitHub App can't reach the repository", body = ErrorBody)))]
async fn connect_github(me: AuthUser, State(s): State<AppState>, Path(name): Path<String>, Json(req): Json<ConnectRepo>) -> ApiResult<Json<AppGithub>> {
    me.require(Scope::AppsDeploy)?;
    Ok(Json(s.github.connect(&me, &name, req).await?))
}

/// Change the branch or folder an app is deployed from, its build command, or
/// whether pull requests get previews. Open a pull request for the workflow
/// after it. Another build command takes signing in with GitHub as someone
/// who can push to the repository.
#[utoipa::path(patch, path = "/apps/{name}/github", tag = "github", security(("token" = [])), params(("name" = String, Path)), request_body = ChangeRepo,
    responses((status = 200, description = "OK", body = AppGithub), (status = 400, description = "The request is invalid", body = ErrorBody),
        (status = 403, description = "You can't push to the repository", body = ErrorBody), (status = 404, description = "Not found, or not connected", body = ErrorBody),
        (status = 409, description = "Sign in with GitHub first", body = ErrorBody)))]
async fn change_github(me: AuthUser, State(s): State<AppState>, Path(name): Path<String>, Json(req): Json<ChangeRepo>) -> ApiResult<Json<AppGithub>> {
    me.require(Scope::AppsDeploy)?;
    Ok(Json(s.github.change(&me, &name, req).await?))
}

/// Deploy an app from its repository no longer. Runs that deploy right now
/// are refused too.
#[utoipa::path(delete, path = "/apps/{name}/github", tag = "github", security(("token" = [])), params(("name" = String, Path)),
    responses((status = 204, description = "Done, no content"), (status = 404, description = "Not found, or not connected", body = ErrorBody)))]
async fn disconnect_github(me: AuthUser, State(s): State<AppState>, Path(name): Path<String>) -> ApiResult<StatusCode> {
    me.require(Scope::AppsDeploy)?;
    s.github.disconnect(&me, &name).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Open a pull request with the GitHub Actions workflow that deploys the
/// app, or bring the open one up to date.
#[utoipa::path(post, path = "/apps/{name}/github/pull-request", tag = "github", security(("token" = [])), params(("name" = String, Path)),
    responses((status = 200, description = "OK", body = WorkflowPullRequest), (status = 404, description = "Not found, or not connected", body = ErrorBody),
        (status = 409, description = "GitHub refused it; the error says why", body = ErrorBody), (status = 503, description = "GitHub can't be reached", body = ErrorBody)))]
async fn open_github_pull_request(me: AuthUser, State(s): State<AppState>, Path(name): Path<String>) -> ApiResult<Json<WorkflowPullRequest>> {
    me.require(Scope::AppsDeploy)?;
    Ok(Json(s.github.pull_request(&me, &name).await?))
}

/// On to the page it began on, or to the console's start with the news that
/// it didn't work.
fn go_on(s: &AppState, next: Result<String, Failed>) -> Response {
    let to = next.unwrap_or_else(|Failed| "/console?github=failed".into());
    with_cookie(Redirect::to(safe_next(&to)).into_response(), session::clear_github(s.login.secure_cookies()))
}

async fn made(State(s): State<AppState>, who: MaybeSession, headers: HeaderMap, Query(q): Query<Back>) -> Response {
    let cookie = session::github(&headers, s.login.secure_cookies());
    let current = who.current.as_ref().map(|(_, u)| u);
    let next = s.github.made_it(&q.state, cookie.as_deref(), q.code.as_deref(), current).await;
    go_on(&s, next)
}

async fn back(State(s): State<AppState>, who: MaybeSession, headers: HeaderMap, Query(q): Query<Back>) -> Response {
    let cookie = session::github(&headers, s.login.secure_cookies());
    let current = who.current.as_ref().map(|(_, u)| u);
    let next = s.github.signed_in(&q.state, cookie.as_deref(), q.code.as_deref(), current).await;
    go_on(&s, next)
}

/// Someone gave the App repositories. Nothing GitHub says here is believed:
/// it's only the way back to the page they came from, which `state` has.
async fn installed(Query(q): Query<Back>) -> Redirect {
    Redirect::to(if q.state.is_empty() { "/console" } else { safe_next(&q.state) })
}
