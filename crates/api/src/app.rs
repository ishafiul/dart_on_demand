//! The router: every feature's routes under `/v1`, the OpenAPI document at
//! `/openapi.json` and its docs at `/docs`.

use std::path::Path;

use axum::extract::Request;
use axum::http::{Method, StatusCode};
use axum::middleware::{from_fn, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use tower::ServiceExt;
use tower_http::services::{ServeDir, ServeFile};
use tower_http::trace::TraceLayer;
use tracing::Instrument;
use utoipa::openapi::security::{Http, HttpAuthScheme, SecurityScheme};
use utoipa::{Modify, OpenApi};
use utoipa_axum::router::OpenApiRouter;
use utoipa_scalar::{Scalar, Servable};

use crate::state::AppState;
use crate::{apps, browser, cron, kv, live, login, nodes, queues, secrets, setup, teams, tokens, users};

#[derive(OpenApi)]
#[openapi(
    info(title = "Deploy API", description = "Accounts, teams, tokens and deploys. `dod` is its client."),
    modifiers(&BearerToken),
    components(schemas(crate::audit::model::About)),
    tags(
        (name = "login", description = "Browser login for dod (OAuth 2 with PKCE)"),
        (name = "setup", description = "First run: the first admin"),
        (name = "users", description = "Accounts"),
        (name = "two-step", description = "Two-step sign-in"),
        (name = "tokens", description = "API tokens"),
        (name = "teams", description = "Teams own apps"),
        (name = "audit", description = "Who did what"),
        (name = "alerts", description = "Problems, and who is told about them"),
        (name = "previews", description = "Versions of an app to try, each at its own address"),
        (name = "github", description = "Deploying apps from GitHub repositories"),
        (name = "log-drains", description = "Other services that apps' logs are sent to"),
        (name = "quotas", description = "What a team may use in all"),
        (name = "builds", description = "Uploaded AOT builds"),
        (name = "apps", description = "Deploys, versions, rollback"),
        (name = "env", description = "App secrets: write-only, encrypted"),
        (name = "kv", description = "Apps' key-value stores: usage, keys and values"),
        (name = "queues", description = "Apps' queues: usage and waiting messages"),
        (name = "cron", description = "Apps' cron jobs: next and last runs"),
        (name = "backups", description = "Backups of the deploy service's own data"),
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
        .merge(crate::quotas::router())
        .merge(crate::audit::router())
        .merge(crate::alerts::router())
        .merge(crate::drains::router())
        .merge(crate::previews::router())
        .merge(crate::github::router())
        .merge(apps::router())
        .merge(crate::app_domains::router())
        .merge(secrets::router())
        .merge(nodes::router())
        .merge(crate::domains::router())
        .merge(crate::updates::router())
        .merge(crate::backup::router())
        .merge(login::console_router())
        .merge(crate::two_step::router())
        .merge(crate::sso::router())
        .merge(setup::router())
        .merge(live::router())
        .merge(crate::work::router())
        .merge(kv::router())
        .merge(queues::router())
        .merge(cron::router());
    OpenApiRouter::with_openapi(ApiDoc::openapi()).nest("/v1", v1).merge(login::oauth_router())
}

/// The service with its own plain sign-in pages, no console.
pub fn router(state: AppState) -> Router {
    with_console(state, None)
}

/// The service, and the console's built files (`web/apps/console`'s
/// `dist/client`) when `console` is given: every path that isn't the API's
/// is a file from there, or the console's page (`_shell.html`), which
/// routes in the browser. The console then has the sign-in and invite
/// pages, so the service's own are left out.
pub fn with_console(state: AppState, console: Option<&Path>) -> Router {
    let (router, api) = routes().split_for_parts();
    let spec = api.clone();
    let router = router
        .route("/health", get(|| async { "ok" }))
        .route("/metrics", get(crate::metrics::metrics))
        .route("/openapi.json", get(move || async move { Json(spec) }))
        .merge(Scalar::with_url("/docs", api).title("Deploy API").custom_html(browser::docs_html()))
        .merge(crate::domains::web_router())
        .merge(crate::sso::web_router())
        .merge(crate::github::web_router());
    let router = match console {
        None => router.merge(login::web_router().merge(setup::web_router()).layer(from_fn(browser::own_forms))),
        Some(dir) => {
            let files = ServeDir::new(dir).fallback(ServeFile::new(dir.join(SHELL)));
            router.merge(login::consent_router().layer(from_fn(browser::own_forms))).fallback(move |req: Request| {
                let files = files.clone();
                async move {
                    // A mistyped API path is a 404, not the console's page.
                    let p = req.uri().path();
                    if p == "/v1" || p.starts_with("/v1/") || p.starts_with("/oauth/") {
                        return StatusCode::NOT_FOUND.into_response();
                    }
                    match files.oneshot(req).await {
                        Ok(res) => res.into_response(),
                        Err(never) => match never {},
                    }
                }
            })
        }
    };
    let headers = browser::Headers::new(console.map(|dir| dir.join(SHELL)).as_deref());
    let headers = from_fn(move |req: Request, next: Next| headers.clone().add(req, next));
    let answers = state.answers.clone();
    let count = from_fn(move |req: Request, next: Next| answers.clone().count(req, next));
    router.layer(from_fn(crate::auth::tell_version)).layer(from_fn(finish)).layer(headers).layer(count).layer(TraceLayer::new_for_http()).with_state(state)
}

/// Runs a request that changes something to its end, even when its client
/// goes away: dropped halfway, it could leave a change made but not written
/// to the audit log, or not sent to the nodes.
async fn finish(req: Request, next: Next) -> Response {
    if matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS) {
        return next.run(req).await;
    }
    match tokio::spawn(next.run(req).in_current_span()).await {
        Ok(res) => res,
        Err(e) if e.is_panic() => std::panic::resume_unwind(e.into_panic()),
        Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

/// The console's page for every route it has, from its SPA build.
pub const SHELL: &str = "_shell.html";

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::routing::post;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    #[tokio::test]
    async fn a_change_finishes_when_its_client_goes_away() {
        // Given a handler that takes a while
        let done = Arc::new(AtomicUsize::new(0));
        let d = done.clone();
        let slow = move || {
            let d = d.clone();
            async move {
                tokio::time::sleep(Duration::from_millis(200)).await;
                d.fetch_add(1, Ordering::SeqCst);
            }
        };
        let app = Router::new().route("/", post(slow.clone()).get(slow)).layer(from_fn(finish));
        // When its clients leave before the answer
        for method in [Method::POST, Method::GET] {
            let req = Request::builder().method(method).uri("/").body(Body::empty()).unwrap();
            assert!(tokio::time::timeout(Duration::from_millis(50), app.clone().oneshot(req)).await.is_err());
        }
        tokio::time::sleep(Duration::from_millis(600)).await;
        // Then only the one that reads was dropped
        assert_eq!(done.load(Ordering::SeqCst), 1);
    }
}
