//! The browser session cookie, for the service's own pages only (the API
//! uses tokens). HttpOnly and SameSite=Lax; Secure over HTTPS.

use std::net::IpAddr;

use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use axum::http::{header, HeaderMap, HeaderValue};

use super::throttle::ClientIp;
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
    cookie(&parts.headers, name(secure)).filter(|v| !v.is_empty() && v.len() <= 128)
}

/// The signed-in browser, if any.
pub struct MaybeSession {
    pub raw: Option<String>,
    pub current: Option<(session::Model, user::Model)>,
}

impl MaybeSession {
    pub fn id(&self) -> Option<i64> {
        self.current.as_ref().map(|(s, _)| s.id)
    }
}

fn cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    headers.get_all(header::COOKIE).iter().filter_map(|v| v.to_str().ok()).find_map(|v| {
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

/// Who signs in, for the list of open sessions.
#[derive(Clone, Debug, Default)]
pub struct Browser {
    pub ip: Option<IpAddr>,
    /// `User-Agent`, at most `MAX_AGENT` characters.
    pub agent: Option<String>,
}

const MAX_AGENT: usize = 300;

impl<S: Send + Sync> FromRequestParts<S> for Browser {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, s: &S) -> Result<Self, Self::Rejection> {
        let ClientIp(ip) = ClientIp::from_request_parts(parts, s).await?;
        let agent = parts.headers.get(header::USER_AGENT).and_then(|v| v.to_str().ok());
        Ok(Browser { ip, agent: agent.map(|a| a.chars().take(MAX_AGENT).collect()) })
    }
}

/// `Firefox on macOS` from a `User-Agent`; None if it names neither. Only
/// to recognise your own sessions: a client can send anything.
pub fn describe(agent: &str) -> Option<String> {
    // In this order: Edge and Opera also say Chrome, and Chrome says Safari.
    let browsers = [("Edg", "Edge"), ("OPR/", "Opera"), ("Firefox/", "Firefox"), ("FxiOS/", "Firefox"), ("CriOS/", "Chrome"),
        ("Chrome/", "Chrome"), ("Safari/", "Safari"), ("curl/", "curl")];
    // iPhones also say Mac OS X, and Android says Linux.
    let systems = [("iPhone", "iPhone"), ("iPad", "iPad"), ("Android", "Android"), ("CrOS", "ChromeOS"), ("Windows", "Windows"),
        ("Mac OS X", "macOS"), ("Linux", "Linux")];
    let find = |known: &[(&str, &'static str)]| known.iter().find(|(k, _)| agent.contains(k)).map(|(_, name)| *name);
    match (find(&browsers), find(&systems)) {
        (Some(b), Some(s)) => Some(format!("{b} on {s}")),
        (b, s) => b.or(s).map(String::from),
    }
}

fn header(name: &str, raw: &str, max_age: u32, secure: bool) -> HeaderValue {
    let secure = if secure { "; Secure" } else { "" };
    HeaderValue::from_str(&format!("{name}={raw}; Path=/; HttpOnly; SameSite=Lax; Max-Age={max_age}{secure}")).unwrap()
}

pub fn set(raw: &str, secure: bool) -> HeaderValue {
    header(name(secure), raw, 43200, secure)
}

pub fn clear(secure: bool) -> HeaderValue {
    header(name(secure), "", 0, secure)
}

/// The cookie of a browser on its way through another service's sign-in.
fn sso_name(secure: bool) -> &'static str {
    match secure {
        true => "__Host-dod_sso",
        false => "dod_sso",
    }
}

pub fn sso(headers: &HeaderMap, secure: bool) -> Option<String> {
    cookie(headers, sso_name(secure)).filter(|v| !v.is_empty())
}

pub fn set_sso(raw: &str, secure: bool) -> HeaderValue {
    header(sso_name(secure), raw, 600, secure)
}

pub fn clear_sso(secure: bool) -> HeaderValue {
    header(sso_name(secure), "", 0, secure)
}

/// The cookie of a browser that is on GitHub's pages for the GitHub App.
fn github_name(secure: bool) -> &'static str {
    match secure {
        true => "__Host-dod_github",
        false => "dod_github",
    }
}

pub fn github(headers: &HeaderMap, secure: bool) -> Option<String> {
    cookie(headers, github_name(secure)).filter(|v| !v.is_empty())
}

pub fn set_github(raw: &str, secure: bool) -> HeaderValue {
    header(github_name(secure), raw, 3600, secure)
}

pub fn clear_github(secure: bool) -> HeaderValue {
    header(github_name(secure), "", 0, secure)
}

#[cfg(test)]
mod tests {
    use super::describe;

    #[test]
    fn names_browsers() {
        let mac = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko)";
        let phone = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko)";
        for (agent, want) in [
            (format!("{mac} Chrome/140.0.0.0 Safari/537.36"), Some("Chrome on macOS")),
            (format!("{mac} Chrome/140.0.0.0 Safari/537.36 Edg/140.0.0.0"), Some("Edge on macOS")),
            (format!("{phone} Version/18.0 Mobile/15E148 Safari/604.1"), Some("Safari on iPhone")),
            ("Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0".into(), Some("Firefox on Linux")),
            ("curl/8.7.1".into(), Some("curl")),
            ("something".into(), None),
        ] {
            assert_eq!(describe(&agent).as_deref(), want, "{agent}");
        }
    }
}
