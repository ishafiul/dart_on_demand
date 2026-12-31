//! Node to node: a request for a cell another node owns is sent there, as
//! the same HTTP an app sends on its socket, with the app in the path:
//!
//! ```text
//! GET /kv/<app>/<BINDING>/<key>        Authorization: Bearer <RUNTIME_PEER_TOKEN>
//! ```
//!
//! The owner answers it itself or with 421 (it no longer has the cell); it
//! never forwards again.
//!
//! **At most once.** A failed forward is tried again (on whichever node owns
//! the cell by then) only when the owner surely didn't run it: the
//! connection never opened, or the owner said 421. Once the request may
//! have reached the owner, a write isn't sent again: the owner may have
//! saved it and lost the answer, and sending it later could overwrite a
//! newer write. The caller gets 503 and decides. Reads change nothing, so
//! they are always tried again. Requests carry no app credentials: the sending node
//! already checked the app may use the binding, and the token proves it is a
//! node. Use it on a private network (or a VPN): it is plain HTTP.

use std::sync::Arc;
use std::time::Duration;

use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::{TokioIo, TokioTimer};
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use tokio::net::TcpListener;

use super::{Action, Entry, Kv, KvError, Outcome, Page, MOVED};
use nodelog::log::{log, Event};

pub struct Client {
    agent: ureq::Agent,
    token: Option<String>,
}

impl Client {
    pub fn new(token: Option<String>) -> Client {
        let agent = ureq::Agent::config_builder()
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(2)))
            .timeout_global(Some(Duration::from_secs(15)))
            .build()
            .into();
        Client { agent, token }
    }

    pub fn call(&self, addr: &str, app: &str, binding: &str, action: &Action) -> Result<Outcome, KvError> {
        let enc = |s: &str| utf8_percent_encode(s, NON_ALPHANUMERIC).to_string();
        let base = format!("{}/kv/{app}/{binding}", addr.trim_end_matches('/'));
        let auth = format!("Bearer {}", self.token.as_deref().unwrap_or(""));
        let sent = match action {
            Action::Get(k) => self.agent.get(format!("{base}/{}", enc(k))).header("authorization", &auth).call(),
            Action::Delete(k) => self.agent.delete(format!("{base}/{}", enc(k))).header("authorization", &auth).call(),
            Action::Put(k, v, ttl) => {
                let mut url = format!("{base}/{}", enc(k));
                if let Some(t) = ttl {
                    url.push_str(&format!("?ttl={}", t.as_secs_f64()));
                }
                self.agent.put(url).header("authorization", &auth).send(v.as_slice())
            }
            Action::List { prefix, cursor, limit } => {
                let mut url = format!("{base}?limit={limit}&prefix={}", enc(prefix));
                if let Some(c) = cursor {
                    url.push_str(&format!("&cursor={}", enc(c)));
                }
                self.agent.get(url).header("authorization", &auth).call()
            }
        };
        let write = matches!(action, Action::Put(..) | Action::Delete(_));
        // Look again (on whichever node has it now), or give up if the
        // owner may have run it already.
        let failed = |e: &dyn std::fmt::Display, reached: bool| {
            if reached && write {
                KvError::unavailable(format!(
                    "node at {addr} didn't answer ({e}); the write may or may not have been saved"
                ))
            } else {
                KvError { status: MOVED, msg: format!("node at {addr}: {e}") }
            }
        };
        let mut resp = sent.map_err(|e| failed(&e, may_have_reached(&e)))?;
        let status = resp.status().as_u16();
        let expires_at = resp.headers().get("x-expires-at").and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok());
        // An answer arrived, so the owner ran it: only a cut-off body here.
        let body = resp.body_mut().with_config().limit(super::MAX_VALUE as u64 * 2).read_to_vec().map_err(|e| failed(&e, true))?;
        match (action, status) {
            (Action::Get(_), 200) => Ok(Outcome::Value(Some(Entry { value: body, expires_at }))),
            (Action::Get(_), 404) => Ok(Outcome::Value(None)),
            (Action::Put(..) | Action::Delete(_), 204) => Ok(Outcome::Done),
            (Action::List { .. }, 200) => serde_json::from_slice::<Page>(&body)
                .map(Outcome::Page)
                .map_err(|e| KvError::internal(format!("node at {addr}: bad list: {e}"))),
            _ => {
                let msg = crate::error_in(&body)
                    .unwrap_or_else(|| String::from_utf8_lossy(&body).into_owned());
                Err(KvError { status, msg })
            }
        }
    }
}

/// Whether a request that failed with `e` may have reached the other node.
/// Only failures before a connection opened prove it didn't.
pub fn may_have_reached(e: &ureq::Error) -> bool {
    use std::io::ErrorKind;
    use ureq::Timeout;
    match e {
        ureq::Error::HostNotFound | ureq::Error::ConnectionFailed | ureq::Error::BadUri(_) => false,
        ureq::Error::Timeout(Timeout::Resolve | Timeout::Connect) => false,
        ureq::Error::Io(io) => !matches!(
            io.kind(),
            ErrorKind::ConnectionRefused | ErrorKind::AddrNotAvailable | ErrorKind::HostUnreachable | ErrorKind::NetworkUnreachable
        ),
        _ => true,
    }
}

/// How long a request's headers may take. Other nodes keep a connection they
/// don't use for 15 seconds.
const HEADERS_WITHIN: Duration = Duration::from_secs(60);

/// Answers other nodes' requests on `listener`: kv (`/kv/...`) and, with
/// `objects`, durable objects (`/do/...`).
pub async fn serve(listener: TcpListener, kv: Arc<Kv>, objects: Option<Arc<crate::objects::Objects>>, token: String) {
    let token = Arc::new(format!("Bearer {token}"));
    let mut errors = nodelog::AcceptErrors::default();
    loop {
        let (stream, _) = match listener.accept().await {
            Ok(c) => c,
            Err(e) => {
                tokio::time::sleep(errors.pause("the port for other nodes", &e)).await;
                continue;
            }
        };
        let (kv, objects, token) = (kv.clone(), objects.clone(), token.clone());
        tokio::spawn(async move {
            let svc = service_fn(move |req: hyper::Request<hyper::body::Incoming>| {
                let (kv, objects, token) = (kv.clone(), objects.clone(), token.clone());
                async move {
                    let ok = req.headers().get("authorization").is_some_and(|v| {
                        let v = v.as_bytes();
                        v.len() == token.len() && v.iter().zip(token.as_bytes()).fold(0, |d, (a, b)| d | (a ^ b)) == 0
                    });
                    if !ok {
                        return Ok::<_, hyper::Error>(crate::error(hyper::StatusCode::UNAUTHORIZED, "bad peer token"));
                    }
                    let path = req.uri().path().to_string();
                    if let (Some(o), true) = (&objects, path.starts_with("/do/")) {
                        return Ok(crate::objects::peer_http(o, &path, req).await);
                    }
                    if let (Some(o), true) = (&objects, path.starts_with("/ws/")) {
                        return Ok(crate::sockets::peer_tunnel(o, &path, req));
                    }
                    let Some((app, rest)) = path.strip_prefix("/kv/").and_then(|r| r.split_once('/')) else {
                        return Ok(crate::error(hyper::StatusCode::NOT_FOUND, "no such endpoint"));
                    };
                    let (app, rest) = (app.to_string(), rest.to_string());
                    Ok(crate::kv_http(kv, app, &rest, None, true, req).await)
                }
            });
            let conn = http1::Builder::new()
                .timer(TokioTimer::new())
                .header_read_timeout(HEADERS_WITHIN)
                .serve_connection(TokioIo::new(stream), svc)
                .with_upgrades();
            // One that sent nothing for that long just closes.
            if let Err(e) = conn.await.or_else(|e| if e.is_timeout() { Ok(()) } else { Err(e) }) {
                log(Event::Warn, "-", format!("kv peer connection: {e}"));
            }
        });
    }
}
