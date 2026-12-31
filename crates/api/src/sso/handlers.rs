use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::model::{ConnectAt, ConnectionDto, SecondStep, SignInOption};
use super::service::{Back, Refused};
use crate::auth::AuthUser;
use crate::error::{ApiResult, ErrorBody};
use crate::login::session::{self, Browser, MaybeSession};
use crate::login::{safe_next, with_cookie};
use crate::state::AppState;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(sign_in_options))
        .routes(routes!(second_step))
        .routes(routes!(list_connections))
        .routes(routes!(connect, disconnect))
}

/// Where the browser goes to sign in with another service, and comes back.
pub fn web_router() -> Router<AppState> {
    Router::new().route("/oauth/start/{provider}", get(start)).route("/oauth/callback/{provider}", get(callback))
}

/// The services people can sign in with, besides a password.
#[utoipa::path(get, path = "/sign-in-options", tag = "session", responses((status = 200, description = "OK", body = Vec<SignInOption>)))]
async fn sign_in_options(State(st): State<AppState>) -> Json<Vec<SignInOption>> {
    Json(st.sso.options())
}

/// The second step after signing in with another service, on an account with
/// two-step sign-in. The browser's cookie says whose.
#[utoipa::path(post, path = "/session/code", tag = "session", request_body = SecondStep,
    responses((status = 204, description = "Signed in"), (status = 401, description = "`two_step`: the code is wrong; else sign in again", body = ErrorBody),
        (status = 429, description = "Too many failed attempts; see Retry-After", body = ErrorBody)))]
async fn second_step(State(st): State<AppState>, b: Browser, headers: HeaderMap, Json(req): Json<SecondStep>) -> ApiResult<Response> {
    let secure = st.login.secure_cookies();
    let u = st.sso.second_step(session::sso(&headers, secure).as_deref(), &req.code, b.ip).await?;
    let (raw, _) = st.login.new_session(u.id, &b).await?;
    let r = with_cookie(StatusCode::NO_CONTENT.into_response(), session::set(&raw, secure));
    Ok(with_cookie(r, session::clear_sso(secure)))
}

/// The services you can sign in with, and which you connected.
#[utoipa::path(get, path = "/me/connections", tag = "session", security(("token" = [])),
    responses((status = 200, description = "OK", body = Vec<ConnectionDto>), (status = 403, description = "The token is narrower than signing in", body = ErrorBody)))]
async fn list_connections(me: AuthUser, State(st): State<AppState>) -> ApiResult<Json<Vec<ConnectionDto>>> {
    Ok(Json(st.sso.connections(&me).await?))
}

/// Connect a service to your account: send the browser to the answer's `url`.
#[utoipa::path(post, path = "/me/connections/{provider}", tag = "session", security(("token" = [])), params(("provider" = String, Path)),
    responses((status = 200, description = "OK", body = ConnectAt), (status = 403, description = "The token is narrower than signing in", body = ErrorBody),
        (status = 404, description = "Not set up on this server", body = ErrorBody), (status = 503, description = "The service can't be reached", body = ErrorBody)))]
async fn connect(me: AuthUser, State(st): State<AppState>, Path(provider): Path<String>) -> ApiResult<Response> {
    let (url, state) = st.sso.start(&provider, "", Some(&me)).await?;
    Ok(with_cookie(Json(ConnectAt { url }).into_response(), session::set_sso(&state, st.login.secure_cookies())))
}

/// Disconnect a service. Refused when it's your only way to sign in.
#[utoipa::path(delete, path = "/me/connections/{provider}", tag = "session", security(("token" = [])), params(("provider" = String, Path)),
    responses((status = 204, description = "Disconnected"), (status = 403, description = "The token is narrower than signing in", body = ErrorBody),
        (status = 404, description = "Not connected", body = ErrorBody), (status = 409, description = "It's your only way to sign in", body = ErrorBody)))]
async fn disconnect(me: AuthUser, State(st): State<AppState>, Path(provider): Path<String>) -> ApiResult<StatusCode> {
    st.sso.disconnect(&me, &provider).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct Start {
    #[serde(default)]
    next: String,
}

async fn start(State(st): State<AppState>, Path(provider): Path<String>, Query(q): Query<Start>) -> Response {
    match st.sso.start(&provider, safe_next(&q.next), None).await {
        Ok((url, state)) => with_cookie(Redirect::to(&url).into_response(), session::set_sso(&state, st.login.secure_cookies())),
        Err(_) => Redirect::to("/login?sso=failed").into_response(),
    }
}

#[derive(Deserialize)]
struct Callback {
    code: Option<String>,
    #[serde(default)]
    state: String,
}

/// The provider sent the browser back. What went wrong is a word in the
/// address, which the page has a sentence for.
async fn callback(
    State(st): State<AppState>,
    s: MaybeSession,
    b: Browser,
    headers: HeaderMap,
    Path(provider): Path<String>,
    Query(q): Query<Callback>,
) -> Response {
    let secure = st.login.secure_cookies();
    let current = s.current.as_ref().map(|(_, u)| u.id);
    let connecting = st.sso.connecting(&q.state);
    let back = st.sso.back(&provider, &q.state, session::sso(&headers, secure).as_deref(), q.code.as_deref(), current).await;
    let to = |path: &str| Redirect::to(path).into_response();
    let r = match back {
        Ok(Back::SignedIn(u, next)) => match st.login.new_session(u.id, &b).await {
            Ok((raw, _)) => with_cookie(to(safe_next(&next)), session::set(&raw, secure)),
            Err(e) => {
                tracing::error!("signing in with {provider}: {e}");
                to("/login?sso=failed")
            }
        },
        Ok(Back::Code(key, next)) => {
            let next = crate::login::pages::urlencode(safe_next(&next));
            return with_cookie(to(&format!("/login?sso=code&next={next}")), session::set_sso(&key, secure));
        }
        Ok(Back::Connected) => to("/console/account"),
        Err(why) => {
            let why = match why {
                Refused::Cancelled => "cancelled",
                Refused::Failed => "failed",
                Refused::NoAccount => "no-account",
                Refused::Taken => "taken",
            };
            to(&format!("{}?sso={why}", if connecting { "/console/account" } else { "/login" }))
        }
    };
    with_cookie(r, session::clear_sso(secure))
}
