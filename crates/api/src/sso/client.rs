//! What's asked of a provider: where to send people, a token for the code
//! they come back with, and who they are.

use std::time::Duration;

use base64::prelude::{Engine, BASE64_STANDARD};
use serde::de::DeserializeOwned;
use serde::Deserialize;

use super::config::{private, Kind, Provider};
use crate::login::pages::urlencode;

/// Who signed in at the provider.
#[derive(Debug, PartialEq)]
pub struct Person {
    pub subject: String,
    /// To show on the Account page.
    pub label: String,
    /// Addresses the provider checked are theirs, the main one first.
    pub emails: Vec<String>,
}

/// An OpenID provider's discovery document.
#[derive(Clone, Deserialize)]
pub struct Discovery {
    issuer: String,
    authorization_endpoint: String,
    token_endpoint: String,
    userinfo_endpoint: String,
    #[serde(default)]
    token_endpoint_auth_methods_supported: Vec<String>,
}

/// Where a provider's parts are.
#[derive(Clone)]
pub struct Endpoints {
    authorize: String,
    token: String,
    userinfo: String,
    /// Send the client's secret in the form, not in a header.
    secret_in_form: bool,
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(15)))
        .max_redirects(0)
        .http_status_as_error(false)
        .build()
        .into()
}

fn read<T: DeserializeOwned>(url: &str, r: Result<ureq::http::Response<ureq::Body>, ureq::Error>) -> Result<T, String> {
    let mut r = r.map_err(|e| format!("{url}: {e}"))?;
    let status = r.status().as_u16();
    if !(200..300).contains(&status) {
        // Its reason helps (`invalid_client`), and holds no secret of ours.
        let why: String = r.body_mut().read_to_string().unwrap_or_default().chars().take(300).collect();
        return Err(format!("{url} answered {status}: {why}"));
    }
    let text = r.body_mut().read_to_string().map_err(|e| format!("{url}: {e}"))?;
    serde_json::from_str(&text).map_err(|e| format!("{url}: {e}"))
}

fn get<T: DeserializeOwned>(url: &str, token: Option<&str>) -> Result<T, String> {
    let mut req = agent().get(url).header("user-agent", "dod-deploy-service").header("accept", "application/json");
    if let Some(t) = token {
        req = req.header("authorization", format!("Bearer {t}"));
    }
    read(url, req.call())
}

impl Provider {
    /// Blocking: an OpenID provider's come from its discovery document.
    pub fn endpoints(&self) -> Result<Endpoints, String> {
        let issuer = match &self.kind {
            Kind::GitHub { site, api } => {
                return Ok(Endpoints {
                    authorize: format!("{site}/login/oauth/authorize"),
                    token: format!("{site}/login/oauth/access_token"),
                    userinfo: format!("{api}/user"),
                    secret_in_form: true,
                })
            }
            Kind::Oidc { issuer } => issuer,
        };
        let d: Discovery = get(&format!("{}/.well-known/openid-configuration", issuer.trim_end_matches('/')), None)?;
        if d.issuer != *issuer {
            return Err(format!("{issuer} says its issuer is {:?}: set API_OIDC_ISSUER to that", d.issuer));
        }
        for url in [&d.authorization_endpoint, &d.token_endpoint, &d.userinfo_endpoint] {
            if !private(url) {
                return Err(format!("{issuer} has an address without https: {url}"));
            }
        }
        Ok(Endpoints {
            authorize: d.authorization_endpoint,
            token: d.token_endpoint,
            userinfo: d.userinfo_endpoint,
            // A header is what the standard means when it says nothing.
            secret_in_form: d.token_endpoint_auth_methods_supported.iter().any(|m| m == "client_secret_post"),
        })
    }

    /// Where to send the browser.
    pub fn authorize_url(&self, at: &Endpoints, redirect: &str, state: &str, challenge: &str) -> String {
        let scope = match self.kind {
            Kind::GitHub { .. } => "user:email",
            Kind::Oidc { .. } => "openid email",
        };
        let query = [
            ("response_type", "code"),
            ("client_id", &self.client_id),
            ("redirect_uri", redirect),
            ("scope", scope),
            ("state", state),
            ("code_challenge", challenge),
            ("code_challenge_method", "S256"),
        ];
        let query = query.iter().map(|(k, v)| format!("{k}={}", urlencode(v))).collect::<Vec<_>>().join("&");
        let sep = if at.authorize.contains('?') { '&' } else { '?' };
        format!("{}{sep}{query}", at.authorize)
    }

    /// Blocking: who the person with this code is.
    pub fn person(&self, at: &Endpoints, code: &str, verifier: &str, redirect: &str) -> Result<Person, String> {
        #[derive(Deserialize)]
        struct Token {
            access_token: Option<String>,
            // GitHub answers 200 with an error in it.
            error: Option<String>,
        }
        let mut form = vec![
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", redirect),
            ("code_verifier", verifier),
        ];
        let mut req = agent().post(&at.token).header("accept", "application/json").header("user-agent", "dod-deploy-service");
        if at.secret_in_form {
            form.extend([("client_id", self.client_id.as_str()), ("client_secret", self.client_secret.as_str())]);
        } else {
            let pair = format!("{}:{}", urlencode(&self.client_id), urlencode(&self.client_secret));
            req = req.header("authorization", format!("Basic {}", BASE64_STANDARD.encode(pair)));
        }
        let t: Token = read(&at.token, req.send_form(form))?;
        let token = t.access_token.ok_or_else(|| format!("{} gave no token: {}", at.token, t.error.unwrap_or_default()))?;
        match self.kind {
            Kind::GitHub { .. } => github(&at.userinfo, &token),
            Kind::Oidc { .. } => oidc(&at.userinfo, &token),
        }
    }
}

fn github(user: &str, token: &str) -> Result<Person, String> {
    #[derive(Deserialize)]
    struct User {
        id: u64,
        login: String,
    }
    #[derive(Deserialize)]
    struct Email {
        email: String,
        primary: bool,
        verified: bool,
    }
    let u: User = get(user, Some(token))?;
    let mut emails: Vec<Email> = get(&format!("{user}/emails"), Some(token))?;
    emails.retain(|e| e.verified);
    emails.sort_by_key(|e| !e.primary);
    Ok(Person { subject: u.id.to_string(), label: u.login, emails: emails.into_iter().map(|e| e.email.to_lowercase()).collect() })
}

fn oidc(userinfo: &str, token: &str) -> Result<Person, String> {
    #[derive(Deserialize)]
    struct Info {
        sub: String,
        email: Option<String>,
        // A string with some providers.
        #[serde(default)]
        email_verified: serde_json::Value,
    }
    let i: Info = get(userinfo, Some(token))?;
    if i.sub.is_empty() {
        return Err(format!("{userinfo} didn't say who it is"));
    }
    let verified = i.email_verified == true || i.email_verified == "true";
    let label = i.email.clone().unwrap_or_else(|| i.sub.clone());
    Ok(Person { subject: i.sub, label, emails: i.email.filter(|_| verified).map(|e| e.to_lowercase()).into_iter().collect() })
}
