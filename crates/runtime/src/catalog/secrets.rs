//! App secrets from the deploy service (`crates/api`), for apps whose
//! manifest says they have some (`secrets > 0`).
//!
//! The node asks with its node token (`RUNTIME_NODE_TOKEN`, from `api node
//! add`) when it starts such an app, and keeps the values only in the
//! app's spec, in memory: never on disk, never in a log. If the service is
//! down, running apps are unaffected; a start fails with a clear error.

use std::collections::BTreeMap;
use std::time::Duration;

use serde::Deserialize;
use ureq::Agent;

pub struct SecretsClient {
    api: String,
    auth: String,
    agent: Agent,
    /// For `changes`, which the service holds open while nothing changes.
    waiting: Agent,
}

/// `GET /v1/node/changes`: what changed since the last look.
#[derive(Deserialize, Debug)]
pub struct Changes {
    pub epoch: String,
    pub seq: u64,
    pub apps: Vec<String>,
    pub full: bool,
}

#[derive(Deserialize)]
struct NodeEnv {
    revision: u64,
    env: BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct ErrorBody {
    error: String,
}

impl SecretsClient {
    pub fn new(api: &str, token: &str) -> SecretsClient {
        let agent: Agent = Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(10)))
            .build()
            .into();
        let waiting: Agent = Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(60)))
            .build()
            .into();
        SecretsClient { api: api.trim_end_matches('/').to_string(), auth: format!("Bearer {token}"), agent, waiting }
    }

    pub fn describe(&self) -> &str {
        &self.api
    }

    /// Which apps changed after `after`, waiting up to `wait` seconds for one.
    pub fn changes(&self, epoch: Option<&str>, after: Option<u64>, wait: u64) -> Result<Changes, String> {
        let mut url = format!("{}/v1/node/changes?wait={wait}", self.api);
        if let (Some(e), Some(a)) = (epoch, after) {
            url.push_str(&format!("&epoch={e}&after={a}"));
        }
        let mut resp = self
            .waiting
            .get(&url)
            .header("authorization", &self.auth)
            .call()
            .map_err(|e| format!("cannot reach the deploy service at {}: {e}", self.api))?;
        match resp.status().as_u16() {
            200 => resp.body_mut().read_json().map_err(|e| format!("unexpected answer from {}: {e}", self.api)),
            401 => Err(format!("{} refused this node's token (RUNTIME_NODE_TOKEN)", self.api)),
            s => Err(format!("{} answered {s} for changes", self.api)),
        }
    }

    /// The app's env values. `at_least` is the revision in its manifest;
    /// an older answer is refused rather than run with stale values.
    pub fn fetch(&self, app: &str, at_least: u64) -> Result<BTreeMap<String, String>, String> {
        let url = format!("{}/v1/node/apps/{app}/env", self.api);
        let mut resp = self
            .agent
            .get(&url)
            .header("authorization", &self.auth)
            .call()
            .map_err(|e| format!("secrets: cannot reach the deploy service at {}: {e}", self.api))?;
        let status = resp.status().as_u16();
        if status != 200 {
            let text = resp.body_mut().read_to_string().unwrap_or_default();
            let msg = serde_json::from_str::<ErrorBody>(&text).map(|e| e.error).unwrap_or(text);
            return Err(match status {
                401 => format!("secrets: {} refused this node's token (RUNTIME_NODE_TOKEN; make one with `api node add`)", self.api),
                _ => format!("secrets: {} answered {status}: {msg}", self.api),
            });
        }
        let got: NodeEnv = resp.body_mut().read_json().map_err(|e| format!("secrets: unexpected answer: {e}"))?;
        if got.revision < at_least {
            return Err(format!("secrets: the service has revision {}, the bucket says {at_least}", got.revision));
        }
        Ok(got.env)
    }
}
