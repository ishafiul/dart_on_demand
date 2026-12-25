use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::model::{AddDomain, AppDomainDto, SetMainDomain};
use crate::auth::scope::Scope;
use crate::auth::AuthUser;
use crate::error::{ApiResult, ErrorBody};
use crate::state::AppState;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list_app_domains, add_app_domain))
        .routes(routes!(check_app_domain))
        .routes(routes!(remove_app_domain))
        .routes(routes!(set_main_domain))
}

/// An app's own domains, with the DNS records they need.
#[utoipa::path(get, path = "/apps/{name}/domains", tag = "apps", security(("token" = [])),
    params(("name" = String, Path)),
    responses((status = 200, description = "OK", body = Vec<AppDomainDto>), (status = 404, description = "Not found", body = ErrorBody)))]
async fn list_app_domains(me: AuthUser, State(s): State<AppState>, Path(name): Path<String>) -> ApiResult<Json<Vec<AppDomainDto>>> {
    me.require(Scope::AppsRead)?;
    Ok(Json(s.app_domains.list(&me, &name).await?))
}

/// Add a domain to an app. It's used once a check found its DNS records.
#[utoipa::path(post, path = "/apps/{name}/domains", tag = "apps", security(("token" = [])),
    params(("name" = String, Path)), request_body = AddDomain,
    responses((status = 201, description = "Added; not used yet", body = AppDomainDto), (status = 400, description = "Not a domain an app can have", body = ErrorBody),
        (status = 404, description = "Not found", body = ErrorBody)))]
async fn add_app_domain(
    me: AuthUser,
    State(s): State<AppState>,
    Path(name): Path<String>,
    Json(req): Json<AddDomain>,
) -> ApiResult<(StatusCode, Json<AppDomainDto>)> {
    me.require(Scope::AppsDeploy)?;
    Ok((StatusCode::CREATED, Json(s.app_domains.add(&me, &name, &req.domain).await?)))
}

/// Check a domain's DNS records. Once they're there, the app is served at the
/// domain.
#[utoipa::path(post, path = "/apps/{name}/domains/{domain}/check", tag = "apps", security(("token" = [])),
    params(("name" = String, Path), ("domain" = String, Path)),
    responses((status = 200, description = "The app is served there", body = AppDomainDto), (status = 400, description = "A record is missing or wrong; the message says which", body = ErrorBody),
        (status = 404, description = "Not found", body = ErrorBody), (status = 409, description = "Another app has it", body = ErrorBody)))]
async fn check_app_domain(
    me: AuthUser,
    State(s): State<AppState>,
    Path((name, domain)): Path<(String, String)>,
) -> ApiResult<Json<AppDomainDto>> {
    me.require(Scope::AppsDeploy)?;
    Ok(Json(s.app_domains.check(&me, &name, &domain).await?))
}

/// Take a domain from an app.
#[utoipa::path(delete, path = "/apps/{name}/domains/{domain}", tag = "apps", security(("token" = [])),
    params(("name" = String, Path), ("domain" = String, Path)),
    responses((status = 204, description = "Done, no content"), (status = 404, description = "Not found", body = ErrorBody)))]
async fn remove_app_domain(
    me: AuthUser,
    State(s): State<AppState>,
    Path((name, domain)): Path<(String, String)>,
) -> ApiResult<StatusCode> {
    me.require(Scope::AppsDeploy)?;
    s.app_domains.remove(&me, &name, &domain).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Make one of the app's domains its main address: visitors of its other
/// addresses are sent there, and the app gets it as `APP_URL` (it restarts).
#[utoipa::path(put, path = "/apps/{name}/main-domain", tag = "apps", security(("token" = [])),
    params(("name" = String, Path)), request_body = SetMainDomain,
    responses((status = 200, description = "OK", body = Vec<AppDomainDto>), (status = 404, description = "Not found", body = ErrorBody),
        (status = 409, description = "The domain isn't checked yet", body = ErrorBody)))]
async fn set_main_domain(
    me: AuthUser,
    State(s): State<AppState>,
    Path(name): Path<String>,
    Json(req): Json<SetMainDomain>,
) -> ApiResult<Json<Vec<AppDomainDto>>> {
    me.require(Scope::AppsDeploy)?;
    Ok(Json(s.app_domains.set_main(&me, &name, req.domain.as_deref()).await?))
}
