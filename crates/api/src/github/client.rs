//! Requests to GitHub.

use std::time::Duration;

use serde_json::Value;

use crate::error::{ApiError, ApiResult};

/// Where GitHub's parts are.
#[derive(Clone, Debug)]
pub struct Hub {
    /// Its pages: `https://github.com`.
    pub site: String,
    pub api: String,
    /// Who signs the identities of workflow runs.
    pub issuer: String,
}

impl Default for Hub {
    fn default() -> Hub {
        Hub {
            site: "https://github.com".into(),
            api: "https://api.github.com".into(),
            issuer: "https://token.actions.githubusercontent.com".into(),
        }
    }
}

/// An answer: its status, and its JSON (null if it isn't any).
pub struct Answer {
    pub status: u16,
    pub body: Value,
}

impl Answer {
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }

    /// The body of a good answer, else an error with what GitHub said.
    /// `doing`: "open the pull request".
    pub fn or_refused(self, doing: &str) -> ApiResult<Value> {
        if self.ok() {
            return Ok(self.body);
        }
        let why = self.body["message"].as_str().unwrap_or("it gave no reason");
        tracing::warn!("GitHub didn't {doing}: {} {}", self.status, self.body);
        Err(ApiError::Conflict(format!("GitHub didn't {doing}: {why} ({})", self.status)))
    }

    pub fn text(&self, key: &str) -> String {
        self.body[key].as_str().unwrap_or_default().to_string()
    }
}

impl Hub {
    /// Asks GitHub's API. `path` starts with `/`.
    pub async fn api(&self, method: &'static str, path: &str, token: Option<&str>, body: Option<Value>) -> ApiResult<Answer> {
        ask(method, format!("{}{path}", self.api), token, body).await
    }

    /// Trades the code someone came back with for their token.
    pub async fn user_token(&self, form: Value) -> ApiResult<Answer> {
        ask("POST", format!("{}/login/oauth/access_token", self.site), None, Some(form)).await
    }

    /// The keys that sign the identities of workflow runs.
    pub async fn keys(&self) -> ApiResult<Value> {
        ask("GET", format!("{}/.well-known/jwks", self.issuer), None, None).await?.or_refused("give its keys")
    }
}

async fn ask(method: &'static str, url: String, token: Option<&str>, body: Option<Value>) -> ApiResult<Answer> {
    let token = token.map(|t| format!("Bearer {t}"));
    tokio::task::spawn_blocking(move || send(method, &url, token, body).map_err(|e| (url, e)))
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .map_err(|(url, e)| {
            tracing::warn!("{url}: {e}");
            ApiError::Unavailable("GitHub can't be reached right now: try again in a moment".into())
        })
}

fn send(method: &str, url: &str, auth: Option<String>, body: Option<Value>) -> Result<Answer, ureq::Error> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(15)))
        // A token goes only where it's meant to.
        .max_redirects(0)
        .max_redirects_will_error(false)
        .http_status_as_error(false)
        .build()
        .into();
    let mut req = ureq::http::Request::builder()
        .method(method)
        .uri(url)
        .header("user-agent", "dod-deploy-service")
        .header("accept", "application/json")
        .header("x-github-api-version", "2022-11-28");
    if let Some(a) = auth {
        req = req.header("authorization", a);
    }
    let mut r = match body {
        Some(b) => agent.run(req.header("content-type", "application/json").body(b.to_string())?)?,
        None => agent.run(req.body(())?)?,
    };
    let status = r.status().as_u16();
    let text = r.body_mut().read_to_string()?;
    Ok(Answer { status, body: serde_json::from_str(&text).unwrap_or_default() })
}
