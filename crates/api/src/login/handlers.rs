use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::get;
use axum::{Form, Json, Router};
use serde::Deserialize;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::model::{
    AcceptInvite, Authorize, Consent, CsrfForm, InviteInfo, LoginForm, SessionDto, SetupForm, SignIn, TokenRequest, TokenResponse,
};
use super::pages::{self, urlencode};
use super::service::LoginService;
use super::session::{self, Browser, MaybeSession};
use crate::auth::SignedIn;
use crate::error::{ApiError, ApiResult, ErrorBody};
use crate::state::AppState;

/// The browser pages (not part of the API document): a plain sign-in,
/// invite and consent flow for when the console isn't served.
pub fn web_router() -> Router<AppState> {
    Router::new()
        .route("/", get(home))
        .route("/login", get(login_page).post(login))
        .route("/logout", axum::routing::post(logout))
        .route("/setup", get(setup_page).post(setup))
        .merge(consent_router())
}

/// Only `dod login`'s consent page. With the console served, it has the
/// sign-in and invite pages, and sends people back here after signing in.
pub fn consent_router() -> Router<AppState> {
    Router::new().route("/oauth/authorize", get(authorize).post(consent))
}

/// The token endpoint `dod login` calls.
pub fn oauth_router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(token))
}

/// The console's sign-in, sign-out and invite endpoints (under `/v1`).
pub fn console_router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(sign_in, sign_out))
        .routes(routes!(get_invite, accept_invite))
        .routes(routes!(list_sessions, end_other_sessions))
        .routes(routes!(end_session))
}

/// Sign in to the console: sets the session cookie (12 hours).
#[utoipa::path(post, path = "/session", tag = "session", request_body = SignIn,
    responses((status = 204, description = "Signed in"), (status = 401, description = "Wrong email or password, or `two_step`: a code is needed too, or it was wrong", body = ErrorBody),
        (status = 429, description = "Too many failed sign-ins for this account or address; see Retry-After", body = ErrorBody)))]
async fn sign_in(State(st): State<AppState>, b: Browser, Json(req): Json<SignIn>) -> ApiResult<Response> {
    let u = st.login.sign_in(&req.email, &req.password, req.code.as_deref(), b.ip).await?;
    let (raw, _) = st.login.new_session(u.id, &b).await?;
    Ok(with_cookie(StatusCode::NO_CONTENT.into_response(), session::set(&raw, st.login.secure_cookies())))
}

/// Sign out of the console: ends the session and clears its cookie.
#[utoipa::path(delete, path = "/session", tag = "session",
    responses((status = 204, description = "Signed out"), (status = 403, description = "Missing the x-dod-console header", body = ErrorBody)))]
async fn sign_out(State(st): State<AppState>, s: MaybeSession, headers: axum::http::HeaderMap) -> ApiResult<Response> {
    if !headers.contains_key(crate::auth::CONSOLE_HEADER) {
        return Err(ApiError::Forbidden(format!("signing out needs the {} header", crate::auth::CONSOLE_HEADER)));
    }
    if let Some(raw) = &s.raw {
        st.login.end_session(raw).await?;
    }
    Ok(with_cookie(StatusCode::NO_CONTENT.into_response(), session::clear(st.login.secure_cookies())))
}

/// Your browsers signed in to the console, newest first.
#[utoipa::path(get, path = "/me/sessions", tag = "session", security(("token" = [])),
    responses((status = 200, description = "OK", body = Vec<SessionDto>), (status = 403, description = "The token is narrower than signing in", body = ErrorBody)))]
async fn list_sessions(SignedIn(me): SignedIn, s: MaybeSession, State(st): State<AppState>) -> ApiResult<Json<Vec<SessionDto>>> {
    Ok(Json(st.login.sessions(&me, s.id()).await?))
}

/// Sign out every other browser. API tokens stay.
#[utoipa::path(delete, path = "/me/sessions", tag = "session", security(("token" = [])),
    responses((status = 204, description = "Signed out"), (status = 403, description = "The token is narrower than signing in", body = ErrorBody)))]
async fn end_other_sessions(SignedIn(me): SignedIn, s: MaybeSession, State(st): State<AppState>) -> ApiResult<StatusCode> {
    st.login.end_other_sessions(&me, s.id()).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Sign out one of your browsers.
#[utoipa::path(delete, path = "/me/sessions/{id}", tag = "session", security(("token" = [])), params(("id" = i64, Path)),
    responses((status = 204, description = "Signed out"), (status = 403, description = "The token is narrower than signing in", body = ErrorBody),
        (status = 404, description = "No such session", body = ErrorBody)))]
async fn end_session(SignedIn(me): SignedIn, State(st): State<AppState>, Path(id): Path<i64>) -> ApiResult<StatusCode> {
    st.login.end_own_session(&me, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The account an invite link is for, while it's unused and unexpired.
#[utoipa::path(get, path = "/invites/{code}", tag = "session", params(("code" = String, Path)),
    responses((status = 200, description = "OK", body = InviteInfo), (status = 404, description = "Invalid, used or expired", body = ErrorBody)))]
async fn get_invite(State(st): State<AppState>, Path(code): Path<String>) -> ApiResult<Json<InviteInfo>> {
    let u = st.login.invite_user(&code).await?;
    let two_step = st.login.two_step.on(u.id).await?.is_some();
    Ok(Json(InviteInfo { two_step, tokens: st.login.token_count(u.id).await?, email: u.email }))
}

/// Accept an invite: set the password, then sign in to the console. The
/// account's other sessions, links and API tokens stop working. An account
/// with two-step sign-in isn't signed in: that takes a code.
#[utoipa::path(post, path = "/invites/{code}", tag = "session", params(("code" = String, Path)), request_body = AcceptInvite,
    responses((status = 204, description = "Password set, signed in"), (status = 400, description = "The password is too weak", body = ErrorBody),
        (status = 404, description = "Invalid, used or expired", body = ErrorBody)))]
async fn accept_invite(State(st): State<AppState>, b: Browser, Path(code): Path<String>, Json(req): Json<AcceptInvite>) -> ApiResult<Response> {
    let u = st.login.accept_invite(&code, &req.password).await?;
    if st.login.two_step.on(u.id).await?.is_some() {
        return Ok(StatusCode::NO_CONTENT.into_response());
    }
    let (raw, _) = st.login.new_session(u.id, &b).await?;
    Ok(with_cookie(StatusCode::NO_CONTENT.into_response(), session::set(&raw, st.login.secure_cookies())))
}

/// Longest `next`: some are kept in memory while someone signs in elsewhere.
const MAX_NEXT: usize = 4096;

/// Only paths on this site, so `next` can't send people elsewhere. Browsers
/// drop tabs and line breaks: with one in it, `/<tab>/evil.com` is `//evil.com`.
pub(crate) fn safe_next(next: &str) -> &str {
    let here = next.starts_with('/') && !next.starts_with("//") && !next.starts_with("/\\");
    if here && next.len() <= MAX_NEXT && !next.contains(|c: char| c.is_control()) {
        next
    } else {
        "/"
    }
}

pub(crate) fn with_cookie(mut r: Response, value: HeaderValue) -> Response {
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

async fn login_page(State(st): State<AppState>, s: MaybeSession, Query(q): Query<Next>) -> Response {
    if s.current.is_some() {
        return Redirect::to(safe_next(&q.next)).into_response();
    }
    // No accounts yet: the first admin is made on the welcome page.
    if st.setup.needed().await.unwrap_or(false) {
        return Redirect::to("/welcome").into_response();
    }
    pages::login(None, "", &q.next)
}

async fn login(State(st): State<AppState>, b: Browser, Form(f): Form<LoginForm>) -> Response {
    match st.login.sign_in(&f.email, &f.password, Some(&f.code), b.ip).await {
        Ok(u) => match st.login.new_session(u.id, &b).await {
            Ok((raw, _)) => with_cookie(Redirect::to(safe_next(&f.next)).into_response(), session::set(&raw, st.login.secure_cookies())),
            Err(e) => internal(e),
        },
        Err(ApiError::Unauthorized) => pages::login(Some("Wrong email or password."), &f.email, &f.next),
        Err(e @ ApiError::TwoStep(_)) => pages::login(Some(&format!("{}.", capitalize(&e.to_string()))), &f.email, &f.next),
        Err(ApiError::TooMany(msg, _)) => pages::login(Some(&format!("{}.", capitalize(&msg))), &f.email, &f.next),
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
        Ok(u) => pages::setup(None, &q.code, &u.email, st.login.token_count(u.id).await.unwrap_or(0)),
        Err(ApiError::NotFound(m)) => pages::message(StatusCode::NOT_FOUND, "Link not valid", &m),
        Err(e) => internal(e),
    }
}

async fn setup(State(st): State<AppState>, b: Browser, Form(f): Form<SetupForm>) -> Response {
    let (email, tokens) = match st.login.invite_user(&f.code).await {
        Ok(u) => (u.email, st.login.token_count(u.id).await.unwrap_or(0)),
        Err(ApiError::NotFound(m)) => return pages::message(StatusCode::NOT_FOUND, "Link not valid", &m),
        Err(e) => return internal(e),
    };
    if f.password != f.confirm {
        return pages::setup(Some("The two passwords differ."), &f.code, &email, tokens);
    }
    match st.login.accept_invite(&f.code, &f.password).await {
        Ok(u) if !matches!(st.login.two_step.on(u.id).await, Ok(None)) => Redirect::to("/login").into_response(),
        Ok(u) => match st.login.new_session(u.id, &b).await {
            Ok((raw, _)) => with_cookie(Redirect::to("/?ok=password").into_response(), session::set(&raw, st.login.secure_cookies())),
            Err(e) => internal(e),
        },
        Err(ApiError::BadRequest(m)) => pages::setup(Some(&m), &f.code, &email, tokens),
        Err(ApiError::NotFound(m)) => pages::message(StatusCode::NOT_FOUND, "Link not valid", &m),
        Err(e) => internal(e),
    }
}

/// The page for an account that has yet to set up the two-step sign-in an
/// admin requires: it can't give `dod` a token before that.
async fn two_step_first(st: &AppState, u: &crate::entity::user::Model) -> Option<Response> {
    match st.login.two_step.must_set_up(u).await {
        Ok(false) => None,
        Ok(true) => {
            let text = "This server requires two-step sign-in. Set it up on the console's Account page, then run dod login again.";
            Some(pages::message(StatusCode::FORBIDDEN, "Set up two-step sign-in", text))
        }
        Err(e) => Some(internal(e)),
    }
}

/// `dod login` opens this: sign in if needed, then the consent screen.
async fn authorize(State(st): State<AppState>, s: MaybeSession, Query(r): Query<Authorize>) -> Response {
    let scopes = match st.login.check(&r, s.current.as_ref().map(|(_, u)| u), true) {
        Ok(a) => a,
        Err(e) => return pages::message(StatusCode::BAD_REQUEST, "Can't sign in", &format!("This login link is broken: {e}. Run dod login again.")),
    };
    let Some((sess, u)) = &s.current else {
        let here = format!("/oauth/authorize?{}", serde_urlencoded(&r));
        return Redirect::to(&format!("/login?next={}", urlencode(&here))).into_response();
    };
    if let Some(page) = two_step_first(&st, u).await {
        return page;
    }
    pages::consent(&u.email, &r, &scopes, &sess.csrf)
}

async fn consent(State(st): State<AppState>, s: MaybeSession, Form(c): Form<Consent>) -> Response {
    let Some((sess, u)) = &s.current else {
        return pages::message(StatusCode::UNAUTHORIZED, "Signed out", "Your session ended. Run dod login again.");
    };
    if sess.csrf != c.csrf {
        return pages::message(StatusCode::FORBIDDEN, "Not allowed", "That form expired. Run dod login again.");
    }
    if let Some(page) = two_step_first(&st, u).await {
        return page;
    }
    let scopes = match st.login.check(&c.req, Some(u), false) {
        Ok(a) => a,
        Err(e) => return pages::message(StatusCode::BAD_REQUEST, "Can't sign in", &e),
    };
    if c.decision != "allow" {
        return Redirect::to(&LoginService::deny(&c.req)).into_response();
    }
    match st.login.approve(u, &c.req, &scopes).await {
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

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}
