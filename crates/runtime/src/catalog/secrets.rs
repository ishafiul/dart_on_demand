//! App secrets from the deploy service (`crates/api`), for apps whose
//! manifest says they have some (`secrets > 0`), when the bucket can't give
//! them: the node has no env key yet, or the bucket has no sealed copy of
//! that revision (see `BucketCatalog::secrets_of`).
//!
//! The node asks with its node token (`RUNTIME_NODE_TOKEN`, from `api node
//! add`) when it starts such an app, and keeps the values only in memory:
//! never on disk, never in a log. It remembers the last values it got for
//! each app, so while the service can't be reached an app that went to
//! sleep still starts, as long as its secrets haven't changed since (the
//! bucket's revision says). A refused token or a removed app is never
//! served from memory. A node that restarts during an outage has nothing
//! remembered: those apps start once the service is back.

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;
use std::time::Duration;

use serde::Deserialize;
use ureq::Agent;

pub struct SecretsClient {
    api: String,
    auth: String,
    agent: Agent,
    /// For `changes`, which the service holds open while nothing changes.
    waiting: Agent,
    /// app -> the last values fetched, and their revision.
    remembered: Mutex<HashMap<String, Remembered>>,
}

/// An app's last fetched secrets: (revision, values).
type Remembered = (u64, BTreeMap<String, String>);

/// A failed fetch: whether the service couldn't be reached (so remembered
/// values may stand in), and why.
struct FetchErr {
    unreachable: bool,
    msg: String,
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
        SecretsClient {
            api: api.trim_end_matches('/').to_string(),
            auth: format!("Bearer {token}"),
            agent,
            waiting,
            remembered: Default::default(),
        }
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

    /// The key that opens secrets sealed in the bucket.
    pub fn env_key(&self) -> Result<store::envseal::EnvKey, String> {
        #[derive(Deserialize)]
        struct Key {
            key: String,
        }
        let url = format!("{}/v1/node/env-key", self.api);
        let mut resp = self
            .agent
            .get(&url)
            .header("authorization", &self.auth)
            .call()
            .map_err(|e| format!("cannot reach the deploy service at {}: {e}", self.api))?;
        match resp.status().as_u16() {
            200 => {
                let k: Key = resp.body_mut().read_json().map_err(|e| format!("unexpected answer from {}: {e}", self.api))?;
                store::envseal::EnvKey::from_hex(&k.key)
            }
            401 => Err(format!("{} refused this node's token (RUNTIME_NODE_TOKEN)", self.api)),
            // An older deploy service, without sealed secrets.
            404 => Err(format!("{} doesn't give env keys: update it", self.api)),
            s => Err(format!("{} answered {s} for the env key", self.api)),
        }
    }

    /// The app's env values. `at_least` is the revision in its manifest;
    /// an older answer is refused rather than run with stale values. While
    /// the service can't be reached, the values last fetched stand in if
    /// they're at least that revision.
    pub fn fetch(&self, app: &str, at_least: u64) -> Result<BTreeMap<String, String>, String> {
        match self.fetch_from_service(app) {
            Ok(got) if got.revision < at_least => {
                Err(format!("secrets: the service has revision {}, the bucket says {at_least}", got.revision))
            }
            Ok(got) => {
                self.remembered.lock().unwrap().insert(app.to_string(), (got.revision, got.env.clone()));
                Ok(got.env)
            }
            Err(e) if e.unreachable => match self.remembered.lock().unwrap().get(app) {
                Some((rev, env)) if *rev >= at_least => {
                    crate::telemetry::log::log(
                        crate::telemetry::log::Event::Warn,
                        app,
                        format!("{}; starting with the secrets it had last", e.msg),
                    );
                    Ok(env.clone())
                }
                Some(_) => Err(format!("{}; its secrets changed since this node last had them", e.msg)),
                None => Err(e.msg),
            },
            Err(e) => {
                // Refused or gone: nothing remembered is used again.
                self.remembered.lock().unwrap().remove(app);
                Err(e.msg)
            }
        }
    }

    fn fetch_from_service(&self, app: &str) -> Result<NodeEnv, FetchErr> {
        let url = format!("{}/v1/node/apps/{app}/env", self.api);
        let unreachable = |msg: String| FetchErr { unreachable: true, msg };
        let mut resp = self
            .agent
            .get(&url)
            .header("authorization", &self.auth)
            .call()
            .map_err(|e| unreachable(format!("secrets: cannot reach the deploy service at {}: {e}", self.api)))?;
        let status = resp.status().as_u16();
        if status != 200 {
            let text = resp.body_mut().read_to_string().unwrap_or_default();
            let msg = serde_json::from_str::<ErrorBody>(&text).map(|e| e.error).unwrap_or(text);
            return Err(match status {
                401 => FetchErr {
                    unreachable: false,
                    msg: format!("secrets: {} refused this node's token (RUNTIME_NODE_TOKEN; make one with `api node add`)", self.api),
                },
                // The service, or the proxy in front of it, is down or overloaded.
                s if s >= 500 => unreachable(format!("secrets: {} answered {s}: {msg}", self.api)),
                s => FetchErr { unreachable: false, msg: format!("secrets: {} answered {s}: {msg}", self.api) },
            });
        }
        resp.body_mut().read_json().map_err(|e| unreachable(format!("secrets: unexpected answer: {e}")))
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    use super::SecretsClient;

    /// A deploy service that answers each request with the next of
    /// `answers`, then goes away (connections refused).
    fn service(answers: Vec<(u16, &'static str)>) -> (String, std::thread::JoinHandle<()>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        let t = std::thread::spawn(move || {
            for (status, body) in answers {
                let (mut s, _) = l.accept().unwrap();
                let mut buf = [0u8; 4096];
                let _ = s.read(&mut buf);
                let resp = format!(
                    "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                s.write_all(resp.as_bytes()).unwrap();
            }
        });
        (url, t)
    }

    #[test]
    fn remembers_secrets_while_the_service_is_down() {
        let ok = r#"{"revision":3,"env":{"KEY":"v"}}"#;
        let (url, t) = service(vec![(200, ok), (503, r#"{"error":"busy"}"#)]);
        let c = SecretsClient::new(&url, "dodn_x");
        assert_eq!(c.fetch("shop", 3).unwrap()["KEY"], "v");
        // 503: the values from before stand in.
        assert_eq!(c.fetch("shop", 3).unwrap()["KEY"], "v");
        t.join().unwrap();
        // Gone entirely: still, at the revision it had.
        assert_eq!(c.fetch("shop", 3).unwrap()["KEY"], "v");
        // Changed since: never the stale values.
        assert!(c.fetch("shop", 4).unwrap_err().contains("changed"), "a newer revision isn't served from memory");
        // Never fetched: nothing to fall back on.
        assert!(c.fetch("blog", 1).is_err());
    }

    #[test]
    fn forgets_secrets_when_refused() {
        let ok = r#"{"revision":1,"env":{"KEY":"v"}}"#;
        let (url, t) = service(vec![(200, ok), (401, r#"{"error":"no"}"#)]);
        let c = SecretsClient::new(&url, "dodn_x");
        c.fetch("shop", 1).unwrap();
        assert!(c.fetch("shop", 1).unwrap_err().contains("refused"));
        t.join().unwrap();
        // The token was refused: down now, but nothing remembered is used.
        assert!(c.fetch("shop", 1).is_err());
    }
}
