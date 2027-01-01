//! What the node offers apps besides traffic: storage they reach on a private
//! Unix socket, `DOD_PLATFORM_SOCKET`, in their own directory. The node knows
//! which app owns each socket, so apps carry no credentials and reach only
//! their own data. The protocol is plain HTTP, so any framework (or language)
//! can use it; the `dod_platform` Dart package wraps it.
//!
//! ```text
//! GET    /kv/<BINDING>/<key>             200 value (x-expires-at: ms), 404
//! PUT    /kv/<BINDING>/<key>?ttl=<secs>  204
//! DELETE /kv/<BINDING>/<key>             204
//! GET    /kv/<BINDING>?prefix=&cursor=&limit=
//!                                        200 {"keys":[{"name","expires_at"}],"cursor"}
//! ```
//!
//! Keys are percent-encoded in the path. Errors are JSON `{"error": "..."}`:
//! 400 bad request, 403 binding not declared, 413 value too large, 429 the
//! app used its writes for the month, 503 not reachable right now (try again).

pub mod kv;
pub mod alarms;
pub mod cron;
pub mod link;
pub mod objects;
pub mod queue;
pub mod sockets;
mod work;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use percent_encoding::percent_decode_str;
use tokio::net::UnixListener;
use tokio::task::JoinHandle;

use nodelog::log::{cont, log, Event};
use kv::{Action, Kv, KvConfig, KvError, Outcome};

/// The message in an `{"error": "..."}` answer, if it is one. Reads that one
/// field and skips the rest, since an app can answer anything.
pub(crate) fn error_in(body: &[u8]) -> Option<String> {
    #[derive(serde::Deserialize)]
    struct ErrorBody {
        error: String,
    }
    serde_json::from_slice::<ErrorBody>(body).ok().map(|b| b.error)
}

/// The node's storage, shared by every app's socket.
pub struct Platform {
    pub kv: Arc<Kv>,
    pub objects: Arc<objects::Objects>,
    front: Arc<std::sync::OnceLock<NewFront>>,
}

/// Makes what answers on one connection from another node.
pub type NewFront = Box<dyn Fn() -> kv::peer::Front + Send + Sync>;

/// Stops an app's platform socket when the app stops.
pub struct Serving(JoinHandle<()>);

impl Drop for Serving {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// What the platform needs from the node's settings (`RUNTIME_*`).
#[derive(Clone, Debug)]
pub struct PlatformConfig {
    /// `RUNTIME_DATA`: this node's id, and its copy of the cells it owns.
    pub data_dir: std::path::PathBuf,
    /// `RUNTIME_BUCKET`: where deploys live; kv data too, unless `kv_bucket`.
    pub bucket: Option<String>,
    /// `RUNTIME_KV_BUCKET`.
    pub kv_bucket: Option<String>,
    /// `RUNTIME_PEER_LISTEN`, `RUNTIME_PEER_URL`, `RUNTIME_PEER_TOKEN`.
    pub peer_listen: Option<String>,
    pub peer_url: Option<String>,
    pub peer_token: Option<String>,
    /// For nodes the deploy service connects (not by hand).
    pub link: Option<link::LinkConfig>,
    pub kv_durability: kv::Durability,
    pub kv_release: Duration,
    pub kv_write_limit: Option<u64>,
    /// `RUNTIME_KV_STORE_MAX_MB` and `RUNTIME_KV_APP_MAX_MB`, in bytes.
    pub kv_store_limit: Option<u64>,
    pub kv_app_limit: Option<u64>,
    /// `RUNTIME_QUEUE_LIMIT`: messages an app may send in a month.
    pub queue_limit: Option<u64>,
}

impl Platform {
    /// Opens kv on the node's bucket (or, without one, a directory in
    /// `RUNTIME_DATA`), and listens for other nodes if configured.
    pub fn open(cfg: &PlatformConfig) -> Result<Arc<Platform>, String> {
        let node = kv::node_id(&cfg.data_dir)?;
        let store = match cfg.kv_bucket.as_ref().or(cfg.bucket.as_ref()) {
            Some(url) => store::blob::open(url)?,
            None => store::blob::open(&cfg.data_dir.join("bucket").to_string_lossy())?,
        };
        if let Err(e) = store.prepare() {
            log(Event::Warn, "-", format!("kv: {e}"));
        }
        let by_hand = cfg.peer_listen.is_some() || cfg.peer_token.is_some();
        let link = match &cfg.link {
            Some(l) if !by_hand => link::Link::open(&cfg.data_dir, l.clone())?,
            _ => link::Link::by_hand(cfg.peer_token.clone()),
        };
        let kv = Kv::open(
            KvConfig {
                dir: cfg.data_dir.join("cells"),
                node: node.clone(),
                addr: cfg.peer_url.clone(),
                link: link.clone(),
                durability: cfg.kv_durability,
                release_after: cfg.kv_release,
                write_limit: cfg.kv_write_limit,
                store_limit: cfg.kv_store_limit,
                app_limit: cfg.kv_app_limit,
            },
            store.clone(),
        )?;
        let objects = Arc::new(objects::Objects::new(kv.clone()));
        objects.set_queue_limit(cfg.queue_limit);
        objects.start();
        let front: Arc<std::sync::OnceLock<NewFront>> = Default::default();
        link.start({
            let (kv, objects, front) = (kv.clone(), objects.clone(), front.clone());
            move |io| kv::peer::connection(io, kv.clone(), Some(objects.clone()), None, front.get().map(|f: &NewFront| f()))
        });
        if let Some(listen) = &cfg.peer_listen {
            let token = cfg.peer_token.clone().ok_or("RUNTIME_PEER_LISTEN needs RUNTIME_PEER_TOKEN")?;
            let l = std::net::TcpListener::bind(listen).map_err(|e| format!("RUNTIME_PEER_LISTEN={listen}: {e}"))?;
            l.set_nonblocking(true).map_err(|e| e.to_string())?;
            let l = tokio::net::TcpListener::from_std(l).map_err(|e| e.to_string())?;
            tokio::spawn(kv::peer::serve(l, kv.clone(), Some(objects.clone()), token));
        }
        log(Event::Info, "-", format!("kv: node {node}, data in {}", store.describe()));
        cont(format!(
            "kv       writes count once {}; {}; peers {}",
            match cfg.kv_durability {
                kv::Durability::Bucket => "in the bucket",
                kv::Durability::Local => "on this disk (RUNTIME_KV_DURABILITY=local)",
            },
            match cfg.kv_write_limit {
                Some(n) => format!("{n} writes per app per month"),
                None => "no write limit".into(),
            },
            match (&cfg.peer_listen, &cfg.peer_url) {
                (Some(l), Some(u)) => format!("on {l}, reached at {u} (plain HTTP, set by hand)"),
                _ if link.managed() => "from the deploy service, encrypted".into(),
                _ => "off (single node)".into(),
            }
        ));
        Ok(Arc::new(Platform { kv, objects, front }))
    }

    /// Who answers the visitors' requests other nodes send here.
    pub fn set_front(&self, f: NewFront) {
        let _ = self.front.set(f);
    }

    /// Serves `app`'s socket at `path` until the returned guard drops: its
    /// `kv` bindings, its durable `objects` bindings and its `queues`. With
    /// `kv_of`, the stores are that app's.
    pub fn serve(self: &Arc<Self>, app: &str, kv_of: Option<&str>, kv: &[String], objects: &[String], queues: &[String], path: &Path) -> Result<Serving, String> {
        let _ = std::fs::remove_file(path);
        let listener = UnixListener::bind(path).map_err(|e| format!("platform socket {}: {e}", path.display()))?;
        match kv_of {
            Some(of) => self.kv.declare_more(of, kv),
            None => self.kv.declare(app, kv),
        }
        let kv_of: Arc<str> = kv_of.unwrap_or(app).into();
        let app: Arc<str> = app.into();
        let allowed: Arc<[String]> = kv.into();
        let declared: Arc<[String]> = objects.into();
        let queues: Arc<[String]> = queues.into();
        let store = self.kv.clone();
        let objs = self.objects.clone();
        Ok(Serving(tokio::spawn(async move {
            let mut errors = nodelog::AcceptErrors::default();
            loop {
                let (stream, _) = match listener.accept().await {
                    Ok(c) => c,
                    Err(e) => {
                        tokio::time::sleep(errors.pause("an app's platform socket", &e)).await;
                        continue;
                    }
                };
                let (store, objs, app, kv_of, allowed, declared, queues) =
                    (store.clone(), objs.clone(), app.clone(), kv_of.clone(), allowed.clone(), declared.clone(), queues.clone());
                tokio::spawn(async move {
                    let svc = service_fn(move |req: Request<Incoming>| {
                        let (store, objs, app, kv_of, allowed, declared, queues) =
                            (store.clone(), objs.clone(), app.clone(), kv_of.clone(), allowed.clone(), declared.clone(), queues.clone());
                        async move {
                            let path = req.uri().path().to_string();
                            let r = if let Some(rest) = path.strip_prefix("/kv/") {
                                kv_http(store, kv_of.to_string(), rest, Some(&allowed), false, req).await
                            } else if path.starts_with("/do/") || path.starts_with("/objects/") {
                                objects::app_http(&objs, &app, &declared, &path, req).await
                            } else if let Some(name) = path.strip_prefix("/cron/") {
                                cron_http(&objs, &app, name, &req).await
                            } else if let Some(name) = path.strip_prefix("/queue/") {
                                queue_http(&objs, &app, &queues, name, req).await
                            } else {
                                error(StatusCode::NOT_FOUND, &format!("no such endpoint: {path}"))
                            };
                            Ok::<_, hyper::Error>(r)
                        }
                    });
                    let _ = http1::Builder::new().serve_connection(TokioIo::new(stream), svc).await;
                });
            }
        })))
    }
}

/// `PUT /cron/<job>?at=<ms>`: the app asks for a run at that time (DELETE: for
/// none).
async fn cron_http(objs: &Arc<objects::Objects>, app: &str, name: &str, req: &Request<Incoming>) -> Response<Full<Bytes>> {
    let at = match *req.method() {
        Method::DELETE => Ok(None),
        Method::PUT => param(req.uri().query().unwrap_or(""), "at")
            .and_then(|at| at.and_then(|at| at.parse().ok()).map(Some).ok_or_else(|| KvError::bad("want ?at=<ms since the epoch>"))),
        _ => return error(StatusCode::METHOD_NOT_ALLOWED, "PUT or DELETE"),
    };
    match (decode(name), at) {
        (Ok(name), Ok(at)) => objects::respond(objs.ask_cron(app, &name, at).await),
        (Err(e), _) | (_, Err(e)) => error(StatusCode::BAD_REQUEST, &e.msg),
    }
}

/// `POST /queue/<name>`: the app sends messages (see `queue::Objects::send_queue`).
async fn queue_http(objs: &Arc<objects::Objects>, app: &str, declared: &[String], name: &str, req: Request<Incoming>) -> Response<Full<Bytes>> {
    if req.method() != Method::POST {
        return error(StatusCode::METHOD_NOT_ALLOWED, "POST");
    }
    if !declared.iter().any(|q| q == name) {
        return error(StatusCode::FORBIDDEN, &format!("no queue {name:?} for {app}: declare it in the app's settings as [[queue]] name = \"{name}\""));
    }
    // JSON in JSON: quotes in a message take more room on the way.
    match Limited::new(req.into_body(), 4 * queue::MAX_BYTES).collect().await {
        Ok(b) => objects::respond(objs.send_queue(app, name, &b.to_bytes()).await),
        Err(_) => error(StatusCode::PAYLOAD_TOO_LARGE, &format!("these messages are over {} bytes together: send fewer at a time", queue::MAX_BYTES)),
    }
}

/// One kv request: `rest` is `<BINDING>[/<key>]`. `allowed`: the bindings
/// the app declared (None for a request from another node, already checked).
pub(crate) async fn kv_http(
    store: Arc<Kv>,
    app: String,
    rest: &str,
    allowed: Option<&[String]>,
    forwarded: bool,
    req: Request<Incoming>,
) -> Response<Full<Bytes>> {
    match kv_request(store, app, rest, allowed, forwarded, req).await {
        Ok(r) => r,
        Err(e) => {
            let status = StatusCode::from_u16(e.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
            error(status, &e.msg)
        }
    }
}

async fn kv_request(
    store: Arc<Kv>,
    app: String,
    rest: &str,
    allowed: Option<&[String]>,
    forwarded: bool,
    req: Request<Incoming>,
) -> Result<Response<Full<Bytes>>, KvError> {
    let query = req.uri().query().unwrap_or("").to_string();
    let (binding, key) = match rest.split_once('/') {
        Some((b, k)) => (b.to_string(), Some(decode(k)?)),
        None => (rest.to_string(), None),
    };
    if let Some(allowed) = allowed {
        if !allowed.contains(&binding) {
            return Err(KvError {
                status: 403,
                msg: format!("no kv binding {binding:?} for {app}: declare it in the app's settings as [[kv]] binding = \"{binding}\""),
            });
        }
    } else if !store::settings::valid_binding(&binding) || !store::valid_name(&app) {
        return Err(KvError::bad("bad app or binding"));
    }
    let action = match (req.method().clone(), key) {
        (Method::GET, None) => {
            let limit = match param(&query, "limit")? {
                Some(l) => l.parse().map_err(|_| KvError::bad(format!("limit {l:?} is not a number")))?,
                None => kv::MAX_LIST,
            };
            Action::List { prefix: param(&query, "prefix")?.unwrap_or_default(), cursor: param(&query, "cursor")?, limit }
        }
        (Method::GET, Some(k)) => Action::Get(k),
        (Method::DELETE, Some(k)) => Action::Delete(k),
        (Method::PUT, Some(k)) => {
            kv::check_key(&k)?;
            let ttl = match param(&query, "ttl")? {
                Some(t) => Some(ttl(&t)?),
                None => None,
            };
            let body = Limited::new(req.into_body(), kv::MAX_VALUE).collect().await.map_err(|_| KvError {
                status: 413,
                msg: format!("value is over the {} byte limit", kv::MAX_VALUE),
            })?;
            Action::Put(k, body.to_bytes().to_vec(), ttl)
        }
        (m, _) => return Err(KvError { status: 405, msg: format!("{m} is not supported here") }),
    };
    let outcome = tokio::task::spawn_blocking(move || store.call(&app, &binding, action, forwarded))
        .await
        .map_err(|e| KvError::internal(e.to_string()))??;
    Ok(match outcome {
        Outcome::Value(Some(e)) => {
            let mut r = Response::builder().header("content-type", "application/octet-stream");
            if let Some(at) = e.expires_at {
                r = r.header("x-expires-at", at);
            }
            r.body(Full::new(Bytes::from(e.value))).unwrap()
        }
        Outcome::Value(None) => empty(StatusCode::NOT_FOUND),
        Outcome::Done => empty(StatusCode::NO_CONTENT),
        Outcome::Page(p) => json(StatusCode::OK, &p),
    })
}

impl Platform {
    /// Lets go of what offline apps store (in the background). It stays, for
    /// when they come back.
    pub fn offline(&self, apps: &[String]) {
        let (kv, apps) = (self.kv.clone(), apps.to_vec());
        // Bucket calls: off the async threads.
        std::thread::spawn(move || apps.iter().for_each(|app| kv.rest(app)));
    }

    /// Deletes what an offline app stored, as its team asked.
    pub fn erase(&self, app: &str) {
        match self.kv.remove_app(app) {
            Ok(()) => log(Event::Info, app, "its stored data is deleted, as asked"),
            Err(e) => log(Event::Warn, app, format!("its stored data was not all deleted: {e}")),
        }
    }
}

fn decode(s: &str) -> Result<String, KvError> {
    percent_decode_str(s).decode_utf8().map(|c| c.into_owned()).map_err(|_| KvError::bad("key is not valid UTF-8"))
}

/// A key's `ttl`: seconds, above 0 and up to [`kv::MAX_TTL`].
fn ttl(text: &str) -> Result<Duration, KvError> {
    let secs = text.parse::<f64>().ok().filter(|s| *s > 0.0).and_then(|s| Duration::try_from_secs_f64(s).ok());
    secs.filter(|t| *t <= kv::MAX_TTL)
        .ok_or_else(|| KvError::bad(format!("ttl {text:?} is not a number of seconds above 0 and up to {}", kv::MAX_TTL.as_secs())))
}

/// A query parameter, percent-decoded (`+` is a space).
fn param(query: &str, name: &str) -> Result<Option<String>, KvError> {
    for pair in query.split('&') {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        if k == name {
            return decode(&v.replace('+', " ")).map(Some);
        }
    }
    Ok(None)
}

pub(crate) fn error(status: StatusCode, msg: &str) -> Response<Full<Bytes>> {
    json(status, &serde_json::json!({ "error": msg }))
}

fn empty(status: StatusCode) -> Response<Full<Bytes>> {
    Response::builder().status(status).body(Full::new(Bytes::new())).unwrap()
}

fn json(status: StatusCode, v: &impl serde::Serialize) -> Response<Full<Bytes>> {
    Response::builder()
        .status(status)
        .header("content-type", "application/json")
        .body(Full::new(Bytes::from(serde_json::to_vec(v).unwrap_or_default())))
        .unwrap()
}

#[cfg(test)]
mod error_tests {
    use super::{error_in, ttl};

    #[test]
    fn times_to_live_are_checked() {
        assert_eq!(ttl("0.5").unwrap().as_millis(), 500);
        assert_eq!(ttl("60").unwrap().as_secs(), 60);
        for bad in ["1e300", "1e19", "1e10", "inf", "NaN", "0", "-1", "soon", ""] {
            assert_eq!(ttl(bad).unwrap_err().status, 400, "{bad}");
        }
    }

    #[test]
    fn reads_only_the_error_message() {
        assert_eq!(error_in(br#"{"error":"no room","more":[{"a":1}]}"#).as_deref(), Some("no room"));
        for other in [&b"boom"[..], b"", b"[]", br#"{"error":5}"#, br#"{"message":"x"}"#] {
            assert_eq!(error_in(other), None);
        }
    }
}
