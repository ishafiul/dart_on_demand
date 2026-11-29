use axum::extract::{Query, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::get;
use axum::{Form, Json, Router};
use serde::Deserialize;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::model::{Authorize, Consent, CsrfForm, LoginForm, SetupForm, TokenRequest, TokenResponse};
use super::pages::{self, urlencode};
use super::service::LoginService;
use super::session::{self, MaybeSession};
use crate::error::{ApiError, ApiResult, ErrorBody};
use crate::state::AppState;

/// The browser pages (not part of the API document).
pub fn web_router() -> Router<AppState> {
    Router::new()
        .route("/", get(home))
        .route("/login", get(login_page).post(login))
        .route("/logout", axum::routing::post(logout))
        .route("/setup", get(setup_page).post(setup))
        .route("/oauth/authorize", get(authorize).post(consent))
}

/// The token endpoint `dod login` calls.
pub fn oauth_router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(token))
}

/// Only paths on this site, so `next` can't send people elsewhere.
fn safe_next(next: &str) -> &str {
    if next.starts_with('/') && !next.starts_with("//") && !next.starts_with("/\\") {
        next
    } else {
        "/"
    }
}

fn with_cookie(mut r: Response, value: HeaderValue) -> Response {
    r.headers_mut().append(header::SET_COOKIE, value);
    r
}

fn internal(e: ApiError) -> Response {
    tracing::error!("{e}");
    pages::message(StatusCode::INTERNAL_SERVER_ERROR, "Something went wrong", "Try again in a moment.")
}

#[derive(Deserialize)]
struct Notice {
    #[serde(default)]
    ok: String,
}

async fn home(s: MaybeSession, Query(n): Query<Notice>) -> Response {
    let ok = (n.ok == "password").then_some("Your password is set.");
    match &s.current {
        Some((sess, u)) => pages::home(Some(&u.email), &sess.csrf, ok),
        None => pages::home(None, "", None),
    }
}

#[derive(Deserialize)]
struct Next {
    #[serde(default)]
    next: String,
}

async fn login_page(s: MaybeSession, Query(q): Query<Next>) -> Response {
    if s.current.is_some() {
        return Redirect::to(safe_next(&q.next)).into_response();
    }
    pages::login(None, "", &q.next)
}

async fn login(State(st): State<AppState>, Form(f): Form<LoginForm>) -> Response {
    match st.login.password_login(&f.email, &f.password).await {
        Ok(u) => match st.login.new_session(u.id).await {
            Ok((raw, _)) => with_cookie(Redirect::to(safe_next(&f.next)).into_response(), session::set(&raw, st.login.secure_cookies())),
            Err(e) => internal(e),
        },
        Err(ApiError::Unauthorized) => pages::login(Some("Wrong email or password."), &f.email, &f.next),
        Err(e) => internal(e),
    }
}

async fn logout(State(st): State<AppState>, s: MaybeSession, Form(f): Form<CsrfForm>) -> Response {
    if let (Some(raw), Some((sess, _))) = (&s.raw, &s.current) {
        if sess.csrf != f.csrf {
            return pages::message(StatusCode::FORBIDDEN, "Not signed out", "That form expired. Go back and try again.");
        }
        if let Err(e) = st.login.end_session(raw).await {
            return internal(e);
        }
    }
    with_cookie(Redirect::to("/login").into_response(), session::clear(st.login.secure_cookies()))
}

#[derive(Deserialize)]
struct Code {
    #[serde(default)]
    code: String,
}

async fn setup_page(State(st): State<AppState>, Query(q): Query<Code>) -> Response {
    match st.login.invite_user(&q.code).await {
        Ok(u) => pages::setup(None, &q.code, &u.email),
        Err(ApiError::NotFound(m)) => pages::message(StatusCode::NOT_FOUND, "Link not valid", &m),
        Err(e) => internal(e),
    }
}

async fn setup(State(st): State<AppState>, Form(f): Form<SetupForm>) -> Response {
    let email = match st.login.invite_user(&f.code).await {
        Ok(u) => u.email,
        Err(ApiError::NotFound(m)) => return pages::message(StatusCode::NOT_FOUND, "Link not valid", &m),
        Err(e) => return internal(e),
    };
    if f.password != f.confirm {
        return pages::setup(Some("The two passwords differ."), &f.code, &email);
    }
    match st.login.accept_invite(&f.code, &f.password).await {
        Ok(u) => match st.login.new_session(u.id).await {
            Ok((raw, _)) => with_cookie(Redirect::to("/?ok=password").into_response(), session::set(&raw, st.login.secure_cookies())),
            Err(e) => internal(e),
        },
        Err(ApiError::BadRequest(m)) => pages::setup(Some(&m), &f.code, &email),
        Err(ApiError::NotFound(m)) => pages::message(StatusCode::NOT_FOUND, "Link not valid", &m),
        Err(e) => internal(e),
    }
}

/// `dod login` opens this: sign in if needed, then the consent screen.
async fn authorize(State(st): State<AppState>, s: MaybeSession, Query(r): Query<Authorize>) -> Response {
    let asked = match st.login.check(&r) {
        Ok(a) => a,
        Err(e) => return pages::message(StatusCode::BAD_REQUEST, "Can't sign in", &format!("This login link is broken: {e}. Run dod login again.")),
    };
    let Some((sess, u)) = &s.current else {
        let here = format!("/oauth/authorize?{}", serde_urlencoded(&r));
        return Redirect::to(&format!("/login?next={}", urlencode(&here))).into_response();
    };
    pages::consent(&u.email, &r, &LoginService::grantable(u, asked), &sess.csrf)
}

async fn consent(State(st): State<AppState>, s: MaybeSession, Form(c): Form<Consent>) -> Response {
    let Some((sess, u)) = &s.current else {
        return pages::message(StatusCode::UNAUTHORIZED, "Signed out", "Your session ended. Run dod login again.");
    };
    if sess.csrf != c.csrf {
        return pages::message(StatusCode::FORBIDDEN, "Not allowed", "That form expired. Run dod login again.");
    }
    let asked = match st.login.check(&c.req) {
        Ok(a) => a,
        Err(e) => return pages::message(StatusCode::BAD_REQUEST, "Can't sign in", &e),
    };
    if c.decision != "allow" {
        return Redirect::to(&LoginService::deny(&c.req)).into_response();
    }
    match st.login.approve(u, &c.req, &LoginService::grantable(u, asked)).await {
        Ok(to) => Redirect::to(&to).into_response(),
        Err(e) => internal(e),
    }
}

fn serde_urlencoded(r: &Authorize) -> String {
    [
        ("response_type", &r.response_type),
        ("client_id", &r.client_id),
        ("redirect_uri", &r.redirect_uri),
        ("state", &r.state),
        ("code_challenge", &r.code_challenge),
        ("code_challenge_method", &r.code_challenge_method),
        ("scope", &r.scope),
        ("device", &r.device),
    ]
    .iter()
    .map(|(k, v)| format!("{k}={}", urlencode(v)))
    .collect::<Vec<_>>()
    .join("&")
}

/// Exchange a code from the consent page for an API token (OAuth 2
/// authorization code with PKCE). Form-encoded, as OAuth clients send it.
#[utoipa::path(post, path = "/oauth/token", tag = "login",
    request_body(content = TokenRequest, content_type = "application/x-www-form-urlencoded"),
    responses((status = 200, description = "OK", body = TokenResponse), (status = 400, description = "The request is invalid", body = ErrorBody)))]
async fn token(State(st): State<AppState>, Form(req): Form<TokenRequest>) -> ApiResult<Json<TokenResponse>> {
    Ok(Json(st.login.exchange(req).await?))
}
