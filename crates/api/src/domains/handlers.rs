use std::net::SocketAddr;

use axum::extract::{ConnectInfo, Path, Query, Request, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::model::{DomainsDto, UpdateDomains};
use crate::auth::AuthUser;
use crate::error::{ApiResult, ErrorBody};
use crate::state::AppState;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(get_domains, update_domains))
}

/// Where the console and apps are reached, and whether HTTPS works (admins).
#[utoipa::path(get, path = "/domains", tag = "domains", security(("token" = [])),
    responses((status = 200, description = "OK", body = DomainsDto), (status = 403, description = "Not an admin", body = ErrorBody)))]
async fn get_domains(me: AuthUser, State(s): State<AppState>) -> ApiResult<Json<DomainsDto>> {
    Ok(Json(s.domains.get(&me).await?))
}

/// Set the console's and the apps' domains (admins). New names must point at
/// this server already; the console's certificate follows within a minute
/// or two, and then the console moves to `https://<its domain>`.
#[utoipa::path(put, path = "/domains", tag = "domains", security(("token" = [])), request_body = UpdateDomains,
    responses((status = 200, description = "Saved", body = DomainsDto), (status = 400, description = "Not a domain, or it doesn't point here yet", body = ErrorBody),
        (status = 403, description = "Not an admin", body = ErrorBody), (status = 409, description = "Installed without Caddy", body = ErrorBody),
        (status = 503, description = "Caddy didn't take the configuration", body = ErrorBody)))]
async fn update_domains(me: AuthUser, State(s): State<AppState>, Json(req): Json<UpdateDomains>) -> ApiResult<Json<DomainsDto>> {
    me.require_admin()?;
    Ok(Json(s.domains.update(&me, req).await?))
}

/// Plain routes: Caddy's question before a certificate, and the answer to
/// a domain check.
pub fn web_router() -> Router<AppState> {
    Router::new().route("/caddy/ask", get(ask)).route("/.well-known/dod-check/{token}", get(check))
}

#[derive(Deserialize)]
struct Ask {
    domain: String,
}

/// 200 if Caddy may get a certificate for `domain`. Only for Caddy itself:
/// on this machine, not passed on by it (which adds X-Forwarded-For).
async fn ask(State(s): State<AppState>, req: Request) -> StatusCode {
    let peer = req.extensions().get::<ConnectInfo<SocketAddr>>().map(|c| c.0.ip());
    let local = peer.is_none_or(|p| p.is_loopback()) && !req.headers().contains_key("x-forwarded-for");
    let Ok(Query(q)) = Query::<Ask>::try_from_uri(req.uri()) else { return StatusCode::BAD_REQUEST };
    match local && matches!(s.domains.allows_certificate(&q.domain).await, Ok(true)) {
        true => StatusCode::OK,
        false => StatusCode::NOT_FOUND,
    }
}

async fn check(State(s): State<AppState>, Path(token): Path<String>) -> Result<String, StatusCode> {
    s.domains.check_answer(&token).ok_or(StatusCode::NOT_FOUND)
}
