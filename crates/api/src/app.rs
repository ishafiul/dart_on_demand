//! The router: every feature's routes under `/v1`, the OpenAPI document at
//! `/openapi.json` and its docs at `/docs`.

use axum::routing::get;
use axum::{Json, Router};
use tower_http::trace::TraceLayer;
use utoipa::openapi::security::{Http, HttpAuthScheme, SecurityScheme};
use utoipa::{Modify, OpenApi};
use utoipa_axum::router::OpenApiRouter;
use utoipa_scalar::{Scalar, Servable};

use crate::state::AppState;
use crate::{apps, kv, live, login, nodes, secrets, teams, tokens, users};

#[derive(OpenApi)]
#[openapi(
    info(title = "Deploy API", description = "Accounts, teams, tokens and deploys. `dod` is its client."),
    modifiers(&BearerToken),
    tags(
        (name = "login", description = "Browser login for dod (OAuth 2 with PKCE)"),
        (name = "users", description = "Accounts"),
        (name = "tokens", description = "API tokens"),
        (name = "teams", description = "Teams own apps"),
        (name = "builds", description = "Uploaded AOT builds"),
        (name = "apps", description = "Deploys, versions, rollback"),
        (name = "env", description = "App secrets: write-only, encrypted"),
        (name = "kv", description = "Apps' key-value stores: usage, keys and values (read-only)"),
        (name = "nodes", description = "Runtime nodes and what they fetch"),
    )
)]
struct ApiDoc;

/// `Authorization: Bearer dod_...`
struct BearerToken;

impl Modify for BearerToken {
    fn modify(&self, api: &mut utoipa::openapi::OpenApi) {
        let c = api.components.get_or_insert_with(Default::default);
        c.add_security_scheme("token", SecurityScheme::Http(Http::new(HttpAuthScheme::Bearer)));
        c.add_security_scheme("node_token", SecurityScheme::Http(Http::new(HttpAuthScheme::Bearer)));
    }
}

/// The OpenAPI document, without serving anything.
pub fn openapi() -> utoipa::openapi::OpenApi {
    routes().split_for_parts().1
}

fn routes() -> OpenApiRouter<AppState> {
    let v1 = OpenApiRouter::new()
        .merge(users::router())
        .merge(tokens::router())
        .merge(teams::router())
        .merge(apps::router())
        .merge(secrets::router())
        .merge(nodes::router())
        .merge(login::console_router())
        .merge(live::router())
        .merge(kv::router());
    OpenApiRouter::with_openapi(ApiDoc::openapi()).nest("/v1", v1).merge(login::oauth_router())
}

pub fn router(state: AppState) -> Router {
    let (router, api) = routes().split_for_parts();
    let spec = api.clone();
    router
        .route("/health", get(|| async { "ok" }))
        .route("/openapi.json", get(move || async move { Json(spec) }))
        .merge(Scalar::with_url("/docs", api))
        .merge(login::web_router())
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}
