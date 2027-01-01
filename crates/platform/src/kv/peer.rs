//! Node to node: a request for a cell another node owns is sent there, as
//! the same HTTP an app sends on its socket, with the app in the path:
//!
//! ```text
//! GET /kv/<app>/<BINDING>/<key>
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
//! already checked the app may use the binding, and the connection proves it is
//! a node (see [`crate::link`]).

use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use http_body_util::Full;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::Request;
use hyper_util::rt::{TokioIo, TokioTimer};
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpListener;

use super::{Action, Entry, Kv, KvError, Outcome, Page, MOVED};
use crate::link::{whole, Body, Failed, Link};
use crate::objects::Objects;
use nodelog::log::{log, Event};

/// How long the owner may take to answer.
const ANSWER_WITHIN: Duration = Duration::from_secs(15);

/// Runs `action` on the node at `addr`. Blocks.
pub fn call(link: &Link, addr: &str, app: &str, binding: &str, action: &Action) -> Result<Outcome, KvError> {
    let enc = |s: &str| utf8_percent_encode(s, NON_ALPHANUMERIC).to_string();
    let base = format!("/kv/{app}/{binding}");
    let (method, path, body) = match action {
        Action::Get(k) => ("GET", format!("{base}/{}", enc(k)), Bytes::new()),
        Action::Delete(k) => ("DELETE", format!("{base}/{}", enc(k)), Bytes::new()),
        Action::Put(k, v, ttl) => {
            let ttl = ttl.map(|t| format!("?ttl={}", t.as_secs_f64())).unwrap_or_default();
            ("PUT", format!("{base}/{}{ttl}", enc(k)), Bytes::from(v.clone()))
        }
        Action::List { prefix, cursor, limit } => {
            let cursor = cursor.as_ref().map(|c| format!("&cursor={}", enc(c))).unwrap_or_default();
            ("GET", format!("{base}?limit={limit}&prefix={}{cursor}", enc(prefix)), Bytes::new())
        }
    };
    let req = Request::builder().method(method).uri(path).body(Full::new(body)).map_err(|e| KvError::internal(e.to_string()))?;
    let write = matches!(action, Action::Put(..) | Action::Delete(_));
    // Look again (on whichever node has it now), or give up if the owner may
    // have run it already.
    let failed = |f: Failed| {
        if f.reached && write {
            KvError::unavailable(format!("the node that has it didn't answer ({}); the write may or may not have been saved", f.why))
        } else {
            KvError { status: MOVED, msg: f.why }
        }
    };
    let resp = link.block_on(link.send(addr, req, ANSWER_WITHIN, super::MAX_VALUE * 2)).map_err(failed)?;
    let expires_at = resp.headers().get("x-expires-at").and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok());
    let status = resp.status().as_u16();
    let body = resp.into_body();
    match (action, status) {
        (Action::Get(_), 200) => Ok(Outcome::Value(Some(Entry { value: body.to_vec(), expires_at }))),
        (Action::Get(_), 404) => Ok(Outcome::Value(None)),
        (Action::Put(..) | Action::Delete(_), 204) => Ok(Outcome::Done),
        (Action::List { .. }, 200) => {
            serde_json::from_slice::<Page>(&body).map(Outcome::Page).map_err(|e| KvError::internal(format!("another node sent a bad list: {e}")))
        }
        _ => {
            let msg = crate::error_in(&body).unwrap_or_else(|| String::from_utf8_lossy(&body).into_owned());
            Err(KvError { status, msg })
        }
    }
}

/// How long a request's headers may take. Other nodes keep a connection they
/// don't use for 20 seconds.
const HEADERS_WITHIN: Duration = Duration::from_secs(60);

/// Answers what other nodes ask of the node itself, not of its data: their
/// visitors' requests. One per connection.
pub type Front = Arc<dyn Fn(Request<hyper::body::Incoming>) -> futures_util::future::BoxFuture<'static, hyper::Response<Body>> + Send + Sync>;

/// On requests for [`Front`]. Nobody but a node gets to send one: it counts
/// only on the encrypted link.
pub const FRONT: &str = "x-dod-front";

/// Answers other nodes' requests on `listener`, over plain HTTP with a shared
/// token: for nodes connected by hand.
pub async fn serve(listener: TcpListener, kv: Arc<Kv>, objects: Option<Arc<Objects>>, token: String) {
    let token: Arc<str> = format!("Bearer {token}").into();
    let mut errors = nodelog::AcceptErrors::default();
    loop {
        match listener.accept().await {
            Ok((stream, _)) => drop(tokio::spawn(connection(stream, kv.clone(), objects.clone(), Some(token.clone()), None))),
            Err(e) => tokio::time::sleep(errors.pause("the port for other nodes", &e)).await,
        }
    }
}

/// Answers the requests on one connection: kv (`/kv/...`) and, with
/// `objects`, durable objects (`/do/...`). With a `token`, each request must
/// carry it; without, the connection itself proved it's a node's.
pub async fn connection<S>(io: S, kv: Arc<Kv>, objects: Option<Arc<Objects>>, token: Option<Arc<str>>, front: Option<Front>)
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let svc = service_fn(move |req: Request<hyper::body::Incoming>| {
        let (kv, objects, token, front) = (kv.clone(), objects.clone(), token.clone(), front.clone());
        async move {
            let ok = token.is_none_or(|token| {
                req.headers().get("authorization").is_some_and(|v| {
                    let v = v.as_bytes();
                    v.len() == token.len() && v.iter().zip(token.as_bytes()).fold(0, |d, (a, b)| d | (a ^ b)) == 0
                })
            });
            if !ok {
                return Ok::<_, hyper::Error>(crate::error(hyper::StatusCode::UNAUTHORIZED, "bad peer token").map(whole));
            }
            if let Some(front) = front.filter(|_| req.headers().contains_key(FRONT)) {
                return Ok(front(req).await);
            }
            let path = req.uri().path().to_string();
            if path == "/ping" {
                return Ok(hyper::Response::new(whole(Bytes::new())));
            }
            if let (Some(o), true) = (&objects, path.starts_with("/do/")) {
                return Ok(crate::objects::peer_http(o, &path, req).await.map(whole));
            }
            if let (Some(o), true) = (&objects, path.starts_with("/ws/")) {
                return Ok(crate::sockets::peer_tunnel(o, &path, req).map(whole));
            }
            let Some((app, rest)) = path.strip_prefix("/kv/").and_then(|r| r.split_once('/')) else {
                return Ok(crate::error(hyper::StatusCode::NOT_FOUND, "no such endpoint").map(whole));
            };
            let (app, rest) = (app.to_string(), rest.to_string());
            Ok(crate::kv_http(kv, app, &rest, None, true, req).await.map(whole))
        }
    });
    let conn = http1::Builder::new()
        .timer(TokioTimer::new())
        .header_read_timeout(HEADERS_WITHIN)
        .serve_connection(TokioIo::new(io), svc)
        .with_upgrades();
    // One that sent nothing for that long just closes.
    if let Err(e) = conn.await.or_else(|e| if e.is_timeout() { Ok(()) } else { Err(e) }) {
        log(Event::Warn, "-", format!("connection from another node: {e}"));
    }
}
