//! The browser session cookie, for the service's own pages only (the API
//! uses tokens). HttpOnly and SameSite=Lax; Secure over HTTPS.

use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use axum::http::{header, HeaderValue};

use crate::entity::{session, user};
use crate::error::ApiError;
use crate::state::AppState;

pub const COOKIE: &str = "dod_session";

/// The signed-in browser, if any.
pub struct MaybeSession {
    pub raw: Option<String>,
    pub current: Option<(session::Model, user::Model)>,
}

pub fn cookie(parts: &Parts, name: &str) -> Option<String> {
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
        let raw = cookie(parts, COOKIE).filter(|v| !v.is_empty() && v.len() <= 128);
        let current = match &raw {
            Some(r) => state.login.session(r).await?,
            None => None,
        };
        Ok(MaybeSession { raw, current })
    }
}

pub fn set(raw: &str, secure: bool) -> HeaderValue {
    let secure = if secure { "; Secure" } else { "" };
    HeaderValue::from_str(&format!("{COOKIE}={raw}; Path=/; HttpOnly; SameSite=Lax; Max-Age=43200{secure}")).unwrap()
}

pub fn clear(secure: bool) -> HeaderValue {
    let secure = if secure { "; Secure" } else { "" };
    HeaderValue::from_str(&format!("{COOKIE}=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0{secure}")).unwrap()
}
