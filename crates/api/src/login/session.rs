//! The browser session cookie, for the service's own pages only (the API
//! uses tokens). HttpOnly and SameSite=Lax; Secure over HTTPS.

use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use axum::http::{header, HeaderValue};

use crate::entity::{session, user};
use crate::error::ApiError;
use crate::state::AppState;

/// Over HTTPS the name starts with `__Host-`: browsers then take the cookie
/// only from this very host, so an app on a sibling domain
/// (`shop.example.com`, next to `deploy.example.com`) can't set one here.
pub fn name(secure: bool) -> &'static str {
    match secure {
        true => "__Host-dod_session",
        false => "dod_session",
    }
}

/// The session cookie this request carries.
pub fn sent(parts: &Parts, secure: bool) -> Option<String> {
    cookie(parts, name(secure)).filter(|v| !v.is_empty() && v.len() <= 128)
}

/// The signed-in browser, if any.
pub struct MaybeSession {
    pub raw: Option<String>,
    pub current: Option<(session::Model, user::Model)>,
}

fn cookie(parts: &Parts, name: &str) -> Option<String> {
    parts.headers.get_all(header::COOKIE).iter().filter_map(|v| v.to_str().ok()).find_map(|v| {
        v.split(';').find_map(|kv| {
            let (k, val) = kv.trim().split_once('=')?;
            (k == name).then(|| val.to_string())
        })
    })
}

impl FromRequestParts<AppState> for MaybeSession {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        let raw = sent(parts, state.login.secure_cookies());
        let current = match &raw {
            Some(r) => state.login.session(r).await?,
            None => None,
        };
        Ok(MaybeSession { raw, current })
    }
}

fn header(raw: &str, max_age: u32, secure: bool) -> HeaderValue {
    let name = name(secure);
    let secure = if secure { "; Secure" } else { "" };
    HeaderValue::from_str(&format!("{name}={raw}; Path=/; HttpOnly; SameSite=Lax; Max-Age={max_age}{secure}")).unwrap()
}

pub fn set(raw: &str, secure: bool) -> HeaderValue {
    header(raw, 43200, secure)
}

pub fn clear(secure: bool) -> HeaderValue {
    header("", 0, secure)
}
