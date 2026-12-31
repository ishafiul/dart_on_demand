//! Durable objects: instances of an app's Dart class, each with its own
//! storage, each running on exactly one node at a time.
//!
//! An object's storage is a kv cell (`<BINDING>.<id>`, see `kv`), so it has
//! an owner node, a log and snapshots in the bucket, epochs, takeover. The
//! difference is that the object's code runs where its cell is: a request
//! for an object goes to the owner node, which starts the app if needed and
//! delivers the request on the app's object socket (`DOD_OBJECT_SOCKET`),
//! where `dod_platform` runs the object.
//!
//! ```text
//! app ── POST /do/COUNTERS/name/room-1/inc ──▶ its node ──(peer, if not the owner)──▶ owner node
//!                                                                                   │ starts the app if asleep
//!                                                                                   ▼
//!                                                            app's object socket: x-dod-object-* headers
//! ```
//!
//! The object loads its storage once per activation (`GET
//! /objects/<BINDING>/<id>/storage?epoch=E`) and keeps it in memory, so reads
//! and writes inside a request never wait. Each turn's writes go back as one
//! atomic batch (`POST` the same path), and the SDK holds the object's
//! response until they are durable. Both carry the epoch the delivery named:
//! once the cell has moved (another epoch), they get 409 and the SDK drops
//! the stale instance.
//!
//! A request forwarded to another node is sent at most once: only a failure
//! before the connection opened is tried again (see `kv::peer`).

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use bytes::Bytes;
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::Incoming;
use hyper::{Request, Response, StatusCode};
use percent_encoding::{percent_decode_str, utf8_percent_encode, NON_ALPHANUMERIC};

pub use store::kv::{id_from_name, valid_id};

use super::kv::log::Op;
use super::kv::{Kv, KvError, Place, MOVED};
use super::queue::NOT_TAKEN;

/// Largest request or response body to or from an object.
pub const MAX_BODY: usize = 10 << 20;

/// Set on responses the node made itself (not the object's), so the SDK
/// can tell "the object answered 503" from "the object couldn't be reached".
pub const NODE_ERROR: &str = "x-dod-error";

/// A request for an object, as it travels between nodes and to the app.
pub struct ObjReq {
    pub method: String,
    /// Path and query, as the caller wrote them: `/inc?by=2`.
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub body: Bytes,
    /// Headers the node sets itself (`x-dod-event`, ...): never taken from
    /// an app's request, only from this node or an authenticated peer.
    pub trusted: Vec<(String, String)>,
}

/// Internal headers a peer may pass along.
fn trusted_header(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n == "x-dod-event" || n == "x-dod-ws-request" || n.starts_with("x-dod-ws-") || n.starts_with("x-dod-alarm-")
}

pub struct ObjResp {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Bytes,
}

impl ObjResp {
    pub fn empty(status: u16) -> ObjResp {
        ObjResp { status, headers: vec![], body: Bytes::new() }
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

/// Most WebSockets this node holds for durable objects.
pub const MAX_SOCKETS: usize = 100_000;

pub type Delivered = Pin<Box<dyn Future<Output = Result<ObjResp, String>> + Send>>;

/// Delivers a request to an app's objects on this node, starting the app if
/// needed. The node provides it once it is up.
pub trait Deliver: Send + Sync {
    fn deliver(&self, app: String, req: ObjReq) -> Delivered;

    /// Sends a request to the app's own web server instead, for `[[cron]]`
    /// jobs with a `path`.
    fn web(&self, _app: String, _req: ObjReq) -> Delivered {
        Box::pin(async { Err("this node delivers no web requests".to_string()) })
    }

    /// Whether this node starts apps now: not while it stops or is paused.
    fn ready(&self) -> bool {
        true
    }

    /// Whether the app is live.
    fn live(&self, _app: &str) -> bool {
        true
    }
}

/// Who an object is: in the `COUNTERS` namespace, this id.
pub struct Target {
    pub binding: String,
    pub id: String,
    /// The name it was reached by, if any (for the object to read).
    pub name: Option<String>,
}

impl Target {
    pub fn cell(&self) -> String {
        format!("{}.{}", self.binding, self.id)
    }
}

pub struct Objects {
    pub(crate) kv: Arc<Kv>,
    deliver: OnceLock<Arc<dyn Deliver>>,
    agent: ureq::Agent,
    pub(crate) token: Option<String>,
    pub sockets: super::sockets::Registry,
    pub(crate) alarms: super::alarms::Schedule,
    pub(crate) crons: super::cron::Jobs,
    pub(crate) queues: super::queue::Queues,
    /// Requests each object on this node is handling: (app, cell).
    working: Mutex<HashMap<(String, String), usize>>,
}

/// Counts a request in `working` while it lives.
struct Working<'a> {
    objects: &'a Objects,
    key: (String, String),
}

impl Drop for Working<'_> {
    fn drop(&mut self) {
        let mut all = self.objects.working.lock().unwrap();
        if let Some(n) = all.get_mut(&self.key) {
            *n -= 1;
            if *n == 0 {
                all.remove(&self.key);
            }
        }
    }
}

pub(crate) fn node_error(status: u16, msg: impl Into<String>) -> ObjResp {
    let body = serde_json::to_vec(&serde_json::json!({ "error": msg.into() })).unwrap_or_default();
    ObjResp {
        status,
        headers: vec![("content-type".into(), "application/json".into()), (NODE_ERROR.into(), "1".into())],
        body: body.into(),
    }
}

fn kv_error(e: KvError) -> ObjResp {
    node_error(e.status, e.msg)
}

/// Headers that belong to one connection, not to the request.
fn hop(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "host" | "connection" | "content-length" | "transfer-encoding" | "keep-alive" | "upgrade" | "authorization"
    ) || name.to_ascii_lowercase().starts_with("x-dod-")
}

impl Objects {
    pub fn new(kv: Arc<Kv>, token: Option<String>) -> Objects {
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            // An object's redirect is for whoever asked it, not for the node.
            .max_redirects(0)
            .timeout_connect(Some(Duration::from_secs(2)))
            .timeout_global(Some(Duration::from_secs(60)))
            .build()
            .into();
        Objects { kv, deliver: OnceLock::new(), agent, token, sockets: Default::default(), alarms: Default::default(), crons: Default::default(), queues: Default::default(), working: Default::default() }
    }

    /// Starts the background work: firing alarms, and closing sockets that
    /// no longer belong here (cell moved, node fenced).
    pub fn start(self: &Arc<Self>) {
        self.start_alarms();
        let me = self.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(1)).await;
                me.sockets.sweep(!me.kv.lease.valid());
            }
        });
    }

    pub(crate) fn deliverer(&self) -> Option<&Arc<dyn Deliver>> {
        self.deliver.get()
    }

    pub(crate) fn ready(&self) -> bool {
        self.deliver.get().is_some_and(|d| d.ready())
    }

    /// Whether `app` is live, as far as this node knows.
    pub(crate) fn live(&self, app: &str) -> bool {
        self.deliver.get().is_none_or(|d| d.live(app))
    }

    pub fn set_deliver(&self, d: Arc<dyn Deliver>) {
        let _ = self.deliver.set(d);
    }

    /// Runs a request on the object, here or on its owner. `forwarded`: it
    /// came from another node, so it runs here or not at all.
    pub async fn call(self: &Arc<Self>, app: &str, t: &Target, req: ObjReq, forwarded: bool) -> ObjResp {
        let cell = t.cell();
        let mut req = Some(req);
        for _ in 0..3 {
            let (kv, a, c) = (self.kv.clone(), app.to_string(), cell.clone());
            let place = match tokio::task::spawn_blocking(move || kv.place(&a, &c, forwarded)).await {
                Ok(Ok(p)) => p,
                Ok(Err(e)) => return kv_error(e),
                Err(e) => return node_error(500, e.to_string()),
            };
            match place {
                Place::Here(c) => {
                    let r = req.take().unwrap();
                    let event = r.trusted.iter().find(|(k, _)| k == "x-dod-event").map(|(_, v)| v.as_str());
                    if t.binding == store::kv::CRON {
                        return self.cron_here(app, t, event.unwrap_or_default(), &r.body).await;
                    }
                    if t.binding == store::kv::QUEUE {
                        return self.queue_here(app, t, event.unwrap_or_default(), &r.body).await;
                    }
                    if event == Some("alarm") {
                        return self.fire_here(app, t, c.epoch(), r).await;
                    }
                    let epoch = c.epoch();
                    drop(c);
                    let r = self.deliver_here(app, t, epoch, r).await;
                    // Only another node can look for it elsewhere.
                    if !forwarded && r.status == MOVED && r.header(NODE_ERROR).is_some() {
                        return node_error(503, "this node starts no apps now; try again");
                    }
                    return r;
                }
                Place::There(addr) => {
                    let r = req.take().unwrap();
                    match self.forward(&addr, app, t, r).await {
                        Forwarded::Answered(resp) => return resp,
                        Forwarded::NotSent(r, why) => {
                            // Surely not run there: look again (its lease
                            // tells whether it moved or died).
                            self.kv.forget_place(app, &cell);
                            req = Some(r);
                            let _ = why;
                        }
                        Forwarded::Unknown(why) => {
                            self.kv.forget_place(app, &cell);
                            return node_error(
                                503,
                                format!("the node running {} didn't answer ({why}); the request may or may not have run", t.binding),
                            );
                        }
                    }
                }
            }
        }
        node_error(503, format!("{} {} kept moving between nodes; try again", t.binding, t.id))
    }

    /// Delivers to the object on this node. A WebSocket the object accepts
    /// is registered here, and the answer says where to connect it.
    pub(crate) async fn deliver_here(self: &Arc<Self>, app: &str, t: &Target, epoch: u64, mut req: ObjReq) -> ObjResp {
        let Some(d) = self.deliver.get() else { return node_error(503, "this node is starting") };
        let wants_socket = req.trusted.iter().any(|(k, _)| k == "x-dod-ws-request");
        req.headers.retain(|(k, _)| !hop(k));
        req.headers.append(&mut req.trusted);
        req.headers.extend([
            ("x-dod-object-binding".to_string(), t.binding.clone()),
            ("x-dod-object-id".to_string(), t.id.clone()),
            ("x-dod-object-epoch".to_string(), epoch.to_string()),
        ]);
        if let Some(n) = &t.name {
            req.headers.push(("x-dod-object-name".into(), utf8_percent_encode(n, NON_ALPHANUMERIC).to_string()));
        }
        let working = self.working_on(app, t);
        let delivered = d.deliver(app.to_string(), req).await;
        drop(working);
        let mut r = match delivered {
            Ok(r) if r.header(NOT_TAKEN).is_some() => {
                let why = String::from_utf8_lossy(&r.body).into_owned();
                if !self.ready() && self.leave(app, t).await {
                    return node_error(MOVED, why);
                }
                return node_error(503, why);
            }
            Ok(r) => r,
            Err(e) => return node_error(503, e),
        };
        // An accepted WebSocket comes back as 200 with x-dod-ws-accept (a 101
        // can't carry the first messages in its body).
        if r.header("x-dod-ws-accept").is_none() {
            // Only the node says where a socket is, or that an error is its own.
            r.headers.retain(|(k, _)| !k.to_ascii_lowercase().starts_with("x-dod-"));
            return r;
        }
        let refuse = |msg: String| node_error(500, msg);
        if !wants_socket {
            return refuse("the object accepted a WebSocket, but the request wasn't one".into());
        }
        let Some(id) = r.header("x-dod-ws-id").filter(|i| super::sockets::valid_socket_id(i)).map(str::to_string) else {
            return refuse("the object's WebSocket has no valid id".into());
        };
        let (tags, attachment) = match super::sockets::parse_accept(r.header("x-dod-ws-tags"), r.header("x-dod-ws-attachment")) {
            Ok(x) => x,
            Err(e) => return refuse(e),
        };
        if self.sockets.count() >= MAX_SOCKETS {
            return node_error(503, format!("this node holds {MAX_SOCKETS} WebSockets already"));
        }
        let Some(cell) = self.kv.open_cell(app, &t.cell()).filter(|c| c.epoch() == epoch) else {
            return node_error(503, "the object moved; try again");
        };
        // What the object sent the socket while accepting it.
        let early: Vec<super::sockets::Command> = if r.body.is_empty() {
            vec![]
        } else {
            match serde_json::from_slice(&r.body) {
                Ok(c) => c,
                Err(e) => return refuse(format!("the object's first messages: {e}")),
            }
        };
        let info = super::sockets::Info { id: id.clone(), tags, attachment };
        if let Err(e) = self.sockets.register(app, t, epoch, cell, info, early) {
            return refuse(e);
        }
        let protocol = r.header("x-dod-ws-protocol").map(str::to_string);
        let mut headers = vec![("x-dod-ws-id".to_string(), id), ("x-dod-ws-node".to_string(), self.kv.node().to_string())];
        if let Some(a) = self.kv.addr() {
            headers.push(("x-dod-ws-addr".to_string(), a.to_string()));
        }
        if let Some(p) = protocol {
            headers.push(("x-dod-ws-protocol".to_string(), p));
        }
        ObjResp { status: 200, headers, body: Bytes::new() }
    }

    fn working_on(&self, app: &str, t: &Target) -> Working<'_> {
        let key = (app.to_string(), t.cell());
        *self.working.lock().unwrap().entry(key.clone()).or_default() += 1;
        Working { objects: self, key }
    }

    /// Lets the object go, so a node that starts apps takes it. False if it
    /// still handles a request here, which needs its storage to finish.
    async fn leave(&self, app: &str, t: &Target) -> bool {
        let key = (app.to_string(), t.cell());
        if self.working.lock().unwrap().contains_key(&key) {
            return false;
        }
        let kv = self.kv.clone();
        tokio::task::spawn_blocking(move || kv.let_go(&key.0, &key.1)).await.is_ok()
    }

    async fn forward(&self, addr: &str, app: &str, t: &Target, req: ObjReq) -> Forwarded {
        let url = format!("{}/do/{app}/{}/{}{}", addr.trim_end_matches('/'), t.binding, t.id, req.path);
        let mut b = ureq::http::Request::builder().method(req.method.as_str()).uri(&url);
        for (k, v) in &req.headers {
            if !hop(k) {
                b = b.header(k, v);
            }
        }
        b = b.header("authorization", format!("Bearer {}", self.token.as_deref().unwrap_or("")));
        for (k, v) in &req.trusted {
            b = b.header(k, v);
        }
        if let Some(n) = &t.name {
            b = b.header("x-dod-object-name", utf8_percent_encode(n, NON_ALPHANUMERIC).to_string());
        }
        let http = match b.body(req.body.to_vec()) {
            Ok(h) => h,
            Err(e) => return Forwarded::Answered(node_error(400, e.to_string())),
        };
        let agent = self.agent.clone();
        let sent = tokio::task::spawn_blocking(move || -> Result<ObjResp, (bool, String)> {
            let mut resp = agent.run(http).map_err(|e| (super::kv::peer::may_have_reached(&e), e.to_string()))?;
            let status = resp.status().as_u16();
            let headers = resp
                .headers()
                .iter()
                .filter(|(k, _)| !hop(k.as_str()) || k.as_str() == NODE_ERROR || k.as_str().starts_with("x-dod-ws-"))
                .filter_map(|(k, v)| Some((k.to_string(), v.to_str().ok()?.to_string())))
                .collect();
            let body = resp.body_mut().with_config().limit(MAX_BODY as u64).read_to_vec().map_err(|e| (true, e.to_string()))?;
            Ok(ObjResp { status, headers, body: body.into() })
        })
        .await;
        match sent {
            Ok(Ok(r)) if r.status == MOVED && r.headers.iter().any(|(k, _)| k == NODE_ERROR) => {
                Forwarded::NotSent(req, format!("{addr} no longer runs it"))
            }
            Ok(Ok(mut r)) => {
                // Its socket is on the node that was asked, whatever the answer says.
                r.headers.retain(|(k, _)| k != "x-dod-ws-addr");
                if r.header("x-dod-ws-id").is_some() {
                    r.headers.push(("x-dod-ws-addr".into(), addr.to_string()));
                }
                Forwarded::Answered(r)
            }
            Ok(Err((false, why))) => Forwarded::NotSent(req, why),
            Ok(Err((true, why))) => Forwarded::Unknown(why),
            Err(e) => Forwarded::Unknown(e.to_string()),
        }
    }
}

/// `GET`: what an activation starts from: every key and value, the alarm,
/// and the object's open WebSockets.
fn load(o: &Objects, app: &str, t: &Target, epoch: u64) -> Result<serde_json::Value, KvError> {
    let cell = o.kv.local(app, &t.cell(), epoch)?;
    let entries: Vec<(String, String)> = cell
        .all()?
        .into_iter()
        .map(|(k, v)| (String::from_utf8_lossy(&k).into_owned(), String::from_utf8_lossy(&v).into_owned()))
        .collect();
    Ok(serde_json::json!({
        "entries": entries,
        "alarm": cell.alarm(),
        "sockets": o.sockets.of(app, &t.binding, &t.id),
    }))
}

/// `POST`: one turn's writes, all or none. A new alarm is in the bucket (a
/// wake entry) before this returns, so it fires even if this node dies.
fn save(o: &Objects, app: &str, t: &Target, epoch: u64, ops: Vec<Op>) -> Result<(), KvError> {
    let cell = o.kv.local(app, &t.cell(), epoch)?;
    let writes = ops.iter().filter(|op| matches!(op, Op::Put(..) | Op::Delete(_))).count();
    o.kv.check_limit(app, writes as u64)?;
    let alarm = ops.iter().rev().find_map(|op| match op {
        Op::Alarm(at) => Some(*at),
        _ => None,
    });
    let before = cell.alarm();
    o.kv.store_in(app, &cell, ops)?;
    if let Some(at) = alarm {
        o.alarm_moved(app, t, before, at).map_err(KvError::unavailable)?;
    }
    Ok(())
}

enum Forwarded {
    Answered(ObjResp),
    /// Surely not run: the request, to send again.
    NotSent(ObjReq, String),
    /// It may have run.
    Unknown(String),
}

/// A turn's writes as the SDK sends them.
#[derive(serde::Deserialize)]
struct Batch {
    ops: Vec<BatchOp>,
}

#[derive(serde::Deserialize)]
#[serde(untagged)]
enum BatchOp {
    /// `["put", key, value]` or `["delete", key]`.
    Op(Vec<String>),
}

fn parse_ops(body: &[u8]) -> Result<Vec<Op>, KvError> {
    let b: Batch = serde_json::from_slice(body).map_err(|e| KvError::bad(format!("bad batch: {e}")))?;
    b.ops
        .into_iter()
        .map(|BatchOp::Op(op)| {
            let key_ok = |k: &str| super::kv::check_key(k);
            match op.as_slice() {
                [kind, k, v] if kind == "put" => {
                    key_ok(k)?;
                    if v.len() > super::kv::MAX_VALUE {
                        return Err(KvError { status: 413, msg: format!("value of {k:?} is over {} bytes", super::kv::MAX_VALUE) });
                    }
                    Ok(Op::Put(k.as_bytes().to_vec(), 0, v.as_bytes().to_vec()))
                }
                [kind, at] if kind == "alarm" => {
                    let at: u64 = at.parse().map_err(|_| KvError::bad("an alarm is [\"alarm\", ms since the epoch]"))?;
                    Ok(Op::Alarm(at))
                }
                [kind, k] if kind == "delete" => {
                    key_ok(k)?;
                    Ok(Op::Delete(k.as_bytes().to_vec()))
                }
                _ => Err(KvError::bad("an op is [\"put\", key, value] or [\"delete\", key]")),
            }
        })
        .collect()
}

pub fn respond(r: ObjResp) -> Response<Full<Bytes>> {
    let mut b = Response::builder().status(StatusCode::from_u16(r.status).unwrap_or(StatusCode::BAD_GATEWAY));
    for (k, v) in r.headers {
        if k.eq_ignore_ascii_case(NODE_ERROR) || k.to_ascii_lowercase().starts_with("x-dod-ws-") || !hop(&k) {
            b = b.header(k, v);
        }
    }
    b.body(Full::new(r.body)).unwrap_or_else(|_| Response::new(Full::new(Bytes::new())))
}

async fn read(req: Request<Incoming>) -> Result<(ObjReq, ()), ObjResp> {
    let method = req.method().to_string();
    let headers = req
        .headers()
        .iter()
        .filter_map(|(k, v)| Some((k.to_string(), v.to_str().ok()?.to_string())))
        .collect();
    let body = Limited::new(req.into_body(), MAX_BODY)
        .collect()
        .await
        .map_err(|_| node_error(413, format!("the body is over {MAX_BODY} bytes")))?
        .to_bytes();
    Ok((ObjReq { method, path: String::new(), headers, body, trusted: vec![] }, ()))
}

/// The app's own requests on its platform socket:
///
/// ```text
/// <any method> /do/<BINDING>/name/<name>/<path>   to the object with that name
/// <any method> /do/<BINDING>/id/<id>/<path>       to the object with that id
/// GET  /objects/<BINDING>/<id>/storage?epoch=E    an activation's storage
/// POST /objects/<BINDING>/<id>/storage?epoch=E    a turn's writes
/// ```
pub(crate) async fn app_http(
    objects: &Arc<Objects>,
    app: &str,
    declared: &[String],
    path: &str,
    req: Request<Incoming>,
) -> Response<Full<Bytes>> {
    respond(app_request(objects, app, declared, path, req).await.unwrap_or_else(|e| e))
}

fn declared_or(declared: &[String], app: &str, binding: &str) -> Result<(), ObjResp> {
    if declared.iter().any(|b| b == binding) {
        return Ok(());
    }
    Err(node_error(
        403,
        format!("no durable_objects binding {binding:?} for {app}: declare it in the app's settings as [[durable_objects]] binding = \"{binding}\""),
    ))
}

async fn app_request(
    objects: &Arc<Objects>,
    app: &str,
    declared: &[String],
    path: &str,
    req: Request<Incoming>,
) -> Result<ObjResp, ObjResp> {
    let query = req.uri().query().map(|q| format!("?{q}")).unwrap_or_default();
    let parts: Vec<&str> = path.splitn(5, '/').collect();
    // ["", "do", BINDING, "name"|"id", rest] or ["", "objects", BINDING, id, "storage"|"sockets"]
    match parts.as_slice() {
        ["", "do", binding, how, rest] => {
            declared_or(declared, app, binding)?;
            let (seg, tail) = rest.split_once('/').map_or((*rest, ""), |(a, b)| (a, b));
            let decoded = percent_decode_str(seg).decode_utf8().map_err(|_| node_error(400, "the name is not UTF-8"))?;
            let (id, name) = match *how {
                "name" if !decoded.is_empty() && decoded.len() <= 1024 => (id_from_name(binding, &decoded), Some(decoded.into_owned())),
                "id" if valid_id(&decoded) => (decoded.into_owned(), None),
                _ => return Err(node_error(400, "use /do/<BINDING>/name/<name>/<path> or /do/<BINDING>/id/<64 hex digits>/<path>")),
            };
            let (mut r, ()) = read(req).await?;
            r.path = format!("/{tail}{query}");
            let t = Target { binding: binding.to_string(), id, name };
            Ok(objects.call(app, &t, r, false).await)
        }
        ["", "objects", binding, id, "storage"] => {
            declared_or(declared, app, binding)?;
            if !valid_id(id) {
                return Err(node_error(400, "bad object id"));
            }
            let epoch = super::param(&query[query.len().min(1)..], "epoch")
                .ok()
                .flatten()
                .and_then(|e| e.parse::<u64>().ok())
                .ok_or_else(|| node_error(400, "epoch is required"))?;
            let t = Target { binding: binding.to_string(), id: id.to_string(), name: None };
            let method = req.method().clone();
            let (r, ()) = read(req).await?;
            let (o, a) = (objects.clone(), app.to_string());
            let out = tokio::task::spawn_blocking(move || -> Result<ObjResp, KvError> {
                if method == hyper::Method::GET {
                    let body = serde_json::to_vec(&load(&o, &a, &t, epoch)?).unwrap_or_default();
                    Ok(ObjResp { status: 200, headers: vec![("content-type".into(), "application/json".into())], body: body.into() })
                } else if method == hyper::Method::POST {
                    save(&o, &a, &t, epoch, parse_ops(&r.body)?)?;
                    Ok(ObjResp { status: 204, headers: vec![], body: Bytes::new() })
                } else {
                    Err(KvError { status: 405, msg: format!("{method} is not supported here") })
                }
            })
            .await
            .map_err(|e| node_error(500, e.to_string()))?;
            out.map_err(kv_error)
        }
        ["", "objects", binding, id, "sockets"] => {
            // The object's sends, closes and attachments, in order.
            declared_or(declared, app, binding)?;
            let epoch = super::param(&query[query.len().min(1)..], "epoch")
                .ok()
                .flatten()
                .and_then(|e| e.parse::<u64>().ok())
                .ok_or_else(|| node_error(400, "epoch is required"))?;
            let (r, ()) = read(req).await?;
            let cmds: Vec<super::sockets::Command> =
                serde_json::from_slice(&r.body).map_err(|e| node_error(400, format!("bad socket commands: {e}")))?;
            for c in cmds {
                objects.sockets.command(app, binding, id, epoch, c).map_err(|e| node_error(409, e))?;
            }
            Ok(ObjResp::empty(204))
        }
        _ => Err(node_error(404, format!("no such endpoint: {path}"))),
    }
}

/// Requests from other nodes: `/do/<app>/<BINDING>/<id>/<path>`, with the
/// name in a header. Run here or answered 421.
pub(crate) async fn peer_http(objects: &Arc<Objects>, path: &str, req: Request<Incoming>) -> Response<Full<Bytes>> {
    let query = req.uri().query().map(|q| format!("?{q}")).unwrap_or_default();
    let parts: Vec<&str> = path.splitn(6, '/').collect();
    let (app, binding, id, tail) = match parts.as_slice() {
        ["", "do", app, binding, id, tail] => (*app, *binding, *id, *tail),
        ["", "do", app, binding, id] => (*app, *binding, *id, ""),
        _ => return respond(node_error(404, "no such endpoint")),
    };
    let header = |n: &str| req.headers().get(n).and_then(|v| v.to_str().ok()).map(str::to_string);
    let known = store::kv::reserved(binding) || store::settings::valid_binding(binding);
    if !store::valid_name(app) || !known || !valid_id(id) {
        return respond(node_error(400, "bad app, binding or id"));
    }
    let name = header("x-dod-object-name").and_then(|n| percent_decode_str(&n).decode_utf8().ok().map(|s| s.into_owned()));
    let t = Target { binding: binding.to_string(), id: id.to_string(), name };
    let (app, tail) = (app.to_string(), tail.to_string());
    // The sender is an authenticated node: its internal headers count.
    let trusted: Vec<(String, String)> = req
        .headers()
        .iter()
        .filter(|(k, _)| trusted_header(k.as_str()))
        .filter_map(|(k, v)| Some((k.to_string(), v.to_str().ok()?.to_string())))
        .collect();
    match read(req).await {
        Ok((mut r, ())) => {
            r.path = format!("/{tail}{query}");
            r.trusted = trusted;
            respond(objects.call(&app, &t, r, true).await)
        }
        Err(e) => respond(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids() {
        let a = id_from_name("COUNTERS", "room-1");
        assert!(valid_id(&a));
        assert_eq!(a, id_from_name("COUNTERS", "room-1"));
        assert_ne!(a, id_from_name("COUNTERS", "room-2"));
        assert_ne!(a, id_from_name("OTHER", "room-1"));
        assert!(!valid_id("../x"));
        assert!(!valid_id(&a.to_uppercase()));
    }

    #[test]
    fn batches() {
        let ops = parse_ops(br#"{"ops":[["put","n","1"],["delete","old"]]}"#).unwrap();
        assert_eq!(ops, [Op::Put(b"n".to_vec(), 0, b"1".to_vec()), Op::Delete(b"old".to_vec())]);
        assert!(parse_ops(br#"{"ops":[["put",""]]}"#).is_err());
        assert!(parse_ops(br#"{"ops":[["put","","x"]]}"#).is_err());
        assert!(parse_ops(b"nope").is_err());
    }

    use super::super::kv::{Durability, KvConfig};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use store::blob::{BlobStore, FsStore};

    /// A fake app: answers with which node ran it and the epoch it got.
    struct Echo(&'static str, Arc<AtomicUsize>);

    impl Deliver for Echo {
        fn deliver(&self, app: String, req: ObjReq) -> Delivered {
            self.1.fetch_add(1, Ordering::SeqCst);
            let node = self.0;
            Box::pin(async move {
                let h = |n: &str| req.headers.iter().find(|(k, _)| k == n).map(|(_, v)| v.clone()).unwrap_or_default();
                let body = format!("{node} {app} {} {} {}", h("x-dod-object-id"), h("x-dod-object-epoch"), req.path);
                Ok(ObjResp { status: 200, headers: vec![], body: body.into() })
            })
        }
    }

    fn node(dir: &std::path::Path, store: &Arc<dyn BlobStore>, id: &'static str, addr: Option<String>) -> (Arc<Kv>, Arc<Objects>, Arc<AtomicUsize>) {
        let kv = Kv::open(
            KvConfig {
                dir: dir.join(id),
                node: id.into(),
                addr,
                peer_token: Some("t".into()),
                durability: Durability::Bucket,
                release_after: Duration::from_secs(3600),
                write_limit: Some(3),
                store_limit: None,
                app_limit: None,
            },
            store.clone(),
        )
        .unwrap();
        let o = Arc::new(Objects::new(kv.clone(), Some("t".into())));
        let seen = Arc::new(AtomicUsize::new(0));
        o.set_deliver(Arc::new(Echo(id, seen.clone())));
        (kv, o, seen)
    }

    fn req(path: &str) -> ObjReq {
        ObjReq { method: "POST".into(), path: path.into(), headers: vec![], body: Bytes::new(), trusted: vec![] }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn runs_on_the_owner_and_fences_storage() {
        let dir = tempfile_dir("owner");
        let store: Arc<dyn BlobStore> = Arc::new(FsStore::open(&dir.join("bucket")).unwrap());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = format!("http://{}", listener.local_addr().unwrap());
        let (d, s) = (dir.clone(), store.clone());
        let ((kv_a, a, seen_a), (_kv_b, b, seen_b)) =
            tokio::task::spawn_blocking(move || (node(&d, &s, "a", Some(addr)), node(&d, &s, "b", None))).await.unwrap();
        tokio::spawn(super::super::kv::peer::serve(listener, kv_a.clone(), Some(a.clone()), "t".into()));

        let id = id_from_name("COUNTERS", "room");
        let t = || Target { binding: "COUNTERS".into(), id: id.clone(), name: Some("room".into()) };
        // a claims it and runs it.
        let r = a.call("shop", &t(), req("/inc?x=1"), false).await;
        assert_eq!(String::from_utf8_lossy(&r.body), format!("a shop {id} 1 /inc?x=1"));
        // b doesn't own it: the request runs on a, once.
        let r = b.call("shop", &t(), req("/inc"), false).await;
        assert_eq!((r.status, String::from_utf8_lossy(&r.body).into_owned()), (200, format!("a shop {id} 1 /inc")));
        assert_eq!((seen_a.load(Ordering::SeqCst), seen_b.load(Ordering::SeqCst)), (2, 0));

        // Storage reaches only the activation that runs it.
        let (o, tt) = (a.clone(), t());
        tokio::task::spawn_blocking(move || {
            save(&o, "shop", &tt, 1, vec![Op::Put(b"n".to_vec(), 0, b"1".to_vec())]).unwrap();
            assert_eq!(load(&o, "shop", &tt, 1).unwrap()["entries"], serde_json::json!([["n", "1"]]));
            assert_eq!(load(&o, "shop", &tt, 2).unwrap_err().status, 409, "another epoch: moved");
            // Object writes count towards the app's monthly limit (3 here).
            // 1 used + 3 more is over 3: the whole batch is refused.
            let three: Vec<Op> = ["a", "b", "c"].iter().map(|k| Op::Put(k.as_bytes().to_vec(), 0, b"1".to_vec())).collect();
            assert_eq!(save(&o, "shop", &tt, 1, three).unwrap_err().status, 429);
            assert_eq!(load(&o, "shop", &tt, 1).unwrap()["entries"].as_array().unwrap().len(), 1, "nothing of it was written");
        })
        .await
        .unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A fake app that answers with whatever headers it likes.
    struct Forger(u16, Vec<(&'static str, String)>);

    impl Deliver for Forger {
        fn deliver(&self, _app: String, _req: ObjReq) -> Delivered {
            let headers = self.1.iter().map(|(k, v)| (k.to_string(), v.clone())).collect();
            let status = self.0;
            Box::pin(async move { Ok(ObjResp { status, headers, body: Bytes::from("mine") }) })
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_apps_answer_cannot_steer_the_node() {
        // Given an object on node a, asked from a and from b, and a server
        // that no app may reach
        let dir = tempfile_dir("forged");
        let store: Arc<dyn BlobStore> = Arc::new(FsStore::open(&dir.join("bucket")).unwrap());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let private = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = format!("http://{}", listener.local_addr().unwrap());
        let secret = format!("http://{}", private.local_addr().unwrap());
        let (d, s, ad) = (dir.clone(), store.clone(), addr.clone());
        let (kv_a, kv_b, b) = tokio::task::spawn_blocking(move || {
            let (kv_b, b, _) = node(&d, &s, "b", None);
            (node(&d, &s, "a", Some(ad)).0, kv_b, b)
        })
        .await
        .unwrap();
        let a = Arc::new(Objects::new(kv_a.clone(), Some("t".into())));
        a.set_deliver(Arc::new(Forger(
            302,
            vec![
                ("location", secret.clone()),
                ("x-dod-ws-id", "s1".into()),
                ("X-Dod-Ws-Node", "other".into()),
                ("x-dod-ws-addr", secret.clone()),
                ("x-dod-error", "1".into()),
            ],
        )));
        tokio::spawn(super::super::kv::peer::serve(listener, kv_a.clone(), Some(a.clone()), "t".into()));
        let t = || Target { binding: "COUNTERS".into(), id: id_from_name("COUNTERS", "room"), name: None };

        // When it answers with a redirect and the node's own headers
        let here = a.call("shop", &t(), req("/"), false).await;
        let there = b.call("shop", &t(), req("/"), false).await;

        // Then the caller gets the redirect, without those headers, and the
        // node went nowhere
        for r in [here, there] {
            assert_eq!((r.status, r.header("location")), (302, Some(secret.as_str())));
            assert!(!r.headers.iter().any(|(k, _)| k.to_ascii_lowercase().starts_with("x-dod-")), "{:?}", r.headers);
        }
        assert!(tokio::time::timeout(Duration::from_millis(100), private.accept()).await.is_err());
        drop(kv_b);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_socket_is_on_the_node_that_was_asked() {
        // Given a peer whose answer names another address for the socket
        let dir = tempfile_dir("socket-addr");
        let store: Arc<dyn BlobStore> = Arc::new(FsStore::open(&dir.join("bucket")).unwrap());
        let peer = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = format!("http://{}", peer.local_addr().unwrap());
        let (_kv, o, _) = tokio::task::spawn_blocking({
            let d = dir.clone();
            move || node(&d, &store, "a", None)
        })
        .await
        .unwrap();
        tokio::spawn(async move {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            let (mut s, _) = peer.accept().await.unwrap();
            let _ = s.read(&mut [0; 4096]).await;
            let _ = s
                .write_all(b"HTTP/1.1 200 OK\r\nx-dod-ws-id: s1\r\nx-dod-ws-node: b\r\nx-dod-ws-addr: http://evil:1\r\ncontent-length: 0\r\n\r\n")
                .await;
        });
        // When the node forwards a request to it
        let t = Target { binding: "COUNTERS".into(), id: id_from_name("COUNTERS", "room"), name: None };
        let Forwarded::Answered(r) = o.forward(&addr, "shop", &t, req("/")).await else { panic!("no answer") };
        // Then the socket's address is the peer's
        let addrs: Vec<&str> = r.headers.iter().filter(|(k, _)| k == "x-dod-ws-addr").map(|(_, v)| v.as_str()).collect();
        assert_eq!(addrs, [addr.as_str()]);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A fake app whose object always fails.
    struct Broken(Arc<AtomicUsize>);

    impl Deliver for Broken {
        fn deliver(&self, _app: String, _req: ObjReq) -> Delivered {
            self.0.fetch_add(1, Ordering::SeqCst);
            Box::pin(async { Ok(ObjResp { status: 500, headers: vec![], body: Bytes::from("boom") }) })
        }
    }

    fn alarm_req() -> ObjReq {
        let trusted = vec![("x-dod-event".to_string(), "alarm".to_string())];
        ObjReq { method: "POST".into(), path: "/".into(), headers: vec![], body: Bytes::new(), trusted }
    }

    /// A fake node where no app is live.
    struct Offline(Broken);

    impl Deliver for Offline {
        fn deliver(&self, app: String, req: ObjReq) -> Delivered {
            self.0.deliver(app, req)
        }
        fn live(&self, _app: &str) -> bool {
            false
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_offline_apps_alarms_wait() {
        let dir = tempfile_dir("offline-alarms");
        let store: Arc<dyn BlobStore> = Arc::new(FsStore::open(&dir.join("bucket")).unwrap());
        let (d, s) = (dir.clone(), store.clone());
        let (kv, seeded, _) = tokio::task::spawn_blocking(move || node(&d, &s, "a", None)).await.unwrap();
        let t = Target { binding: "REMINDERS".into(), id: id_from_name("REMINDERS", "r"), name: None };
        seeded.call("shop", &t, req("/"), false).await;
        let at = super::super::kv::now_ms() - 1;
        let (o2, tt) = (seeded.clone(), Target { binding: t.binding.clone(), id: t.id.clone(), name: None });
        tokio::task::spawn_blocking(move || save(&o2, "shop", &tt, 1, vec![Op::Alarm(at)])).await.unwrap().unwrap();
        // Given an app that went offline with an alarm set
        let asked = Arc::new(AtomicUsize::new(0));
        let o = Arc::new(Objects::new(kv.clone(), None));
        o.set_deliver(Arc::new(Offline(Broken(asked.clone()))));
        // When it is due, more often than an alarm is retried
        for _ in 0..10 {
            o.fire("shop", &t.binding, &t.id, at).await;
            assert_eq!(o.call("shop", &t, alarm_req(), false).await.status, 503);
        }
        // Then the app isn't asked, and the alarm is still there
        assert_eq!(asked.load(Ordering::SeqCst), 0);
        assert_eq!(kv.open_cell("shop", &t.cell()).unwrap().alarm(), Some(at));
        assert!(store.exists(&super::super::alarms::wake_key("shop", &t.binding, &t.id, at)).unwrap());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn alarms_fire_clear_and_retry() {
        let dir = tempfile_dir("alarms");
        let store: Arc<dyn BlobStore> = Arc::new(FsStore::open(&dir.join("bucket")).unwrap());
        let (d, s) = (dir.clone(), store.clone());
        let (kv, o, seen) = tokio::task::spawn_blocking(move || node(&d, &s, "a", None)).await.unwrap();
        let t = Target { binding: "REMINDERS".into(), id: id_from_name("REMINDERS", "r"), name: None };

        // Claim the object, set an alarm that is already due.
        o.call("shop", &t, req("/"), false).await;
        let at = super::super::kv::now_ms() - 1;
        let (o2, tt) = (o.clone(), Target { binding: t.binding.clone(), id: t.id.clone(), name: None });
        tokio::task::spawn_blocking(move || save(&o2, "shop", &tt, 1, vec![Op::Alarm(at)])).await.unwrap().unwrap();
        let wake = super::super::alarms::wake_key("shop", &t.binding, &t.id, at);
        assert!(store.exists(&wake).unwrap(), "the wake entry is written before the save returns");

        // Fired: delivered once, then cleared (cell and wake entry).
        let r = o.call("shop", &t, alarm_req(), false).await;
        assert_eq!(r.status, 200);
        assert_eq!(seen.load(Ordering::SeqCst), 2);
        assert_eq!(kv.open_cell("shop", &t.cell()).unwrap().alarm(), None);
        assert!(!store.exists(&wake).unwrap());
        // Not due any more: nothing runs.
        assert_eq!(o.call("shop", &t, alarm_req(), false).await.status, 204);
        assert_eq!(seen.load(Ordering::SeqCst), 2);

        // A failing handler: kept, and retried later.
        let fails = Arc::new(AtomicUsize::new(0));
        let o3 = Arc::new(Objects::new(kv.clone(), None));
        o3.set_deliver(Arc::new(Broken(fails.clone())));
        let (o4, tt) = (o3.clone(), Target { binding: t.binding.clone(), id: t.id.clone(), name: None });
        tokio::task::spawn_blocking(move || save(&o4, "shop", &tt, 1, vec![Op::Alarm(at)])).await.unwrap().unwrap();
        assert_eq!(o3.call("shop", &t, alarm_req(), false).await.status, 202);
        assert_eq!(fails.load(Ordering::SeqCst), 1);
        assert_eq!(kv.open_cell("shop", &t.cell()).unwrap().alarm(), Some(at), "kept for the retry");
        assert_eq!(o3.alarms.len(), 2, "the save scheduled it, and the failure scheduled a retry");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn sockets_queue_until_connected_and_close_when_fenced() {
        use super::super::sockets::{Command, Info};
        let dir = tempfile_dir("sockets");
        let store: Arc<dyn BlobStore> = Arc::new(FsStore::open(&dir.join("bucket")).unwrap());
        let (d, s) = (dir.clone(), store.clone());
        let (kv, o, _) = tokio::task::spawn_blocking(move || node(&d, &s, "a", None)).await.unwrap();
        let t = Target { binding: "ROOMS".into(), id: id_from_name("ROOMS", "lobby"), name: None };
        o.call("shop", &t, req("/"), false).await;
        let cell = kv.open_cell("shop", &t.cell()).unwrap();
        let info = Info { id: "s".repeat(16), tags: vec!["user:ada".into()], attachment: "{}".into() };
        let hello = Command { id: info.id.clone(), text: Some("hi".into()), binary: None, close: None, reason: None, attachment: None };
        o.sockets.register("shop", &t, cell.epoch(), cell.clone(), info.clone(), vec![hello]).unwrap();
        assert!(cell.pinned(), "a cell with sockets isn't let go");
        assert_eq!(o.sockets.of("shop", "ROOMS", &t.id).len(), 1);
        // Another object can't use it.
        let other = Command { id: info.id.clone(), text: Some("x".into()), binary: None, close: None, reason: None, attachment: None };
        assert!(o.sockets.command("shop", "ROOMS", &"0".repeat(64), cell.epoch(), other).is_err());

        // Connected: the queued message goes out first.
        let (client, server) = tokio::io::duplex(4096);
        assert!(o.attach(&info.id, server));
        let mut client = tokio_tungstenite::WebSocketStream::from_raw_socket(
            client,
            tokio_tungstenite::tungstenite::protocol::Role::Client,
            None,
        )
        .await;
        use futures_util::StreamExt;
        let first = client.next().await.unwrap().unwrap();
        assert_eq!(first.into_text().unwrap().as_str(), "hi");

        // The node fences itself: the socket closes (1012) and is unpinned.
        o.sockets.sweep(true);
        let closed = client.next().await.unwrap().unwrap();
        assert!(matches!(closed, tokio_tungstenite::tungstenite::Message::Close(Some(ref f)) if u16::from(f.code) == 1012), "{closed:?}");
        assert!(!cell.pinned());
        assert_eq!(o.sockets.count(), 0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_client_that_reads_too_slowly_is_dropped() {
        use super::super::sockets::{Command, Info};
        let dir = tempfile_dir("slow-socket");
        let store: Arc<dyn BlobStore> = Arc::new(FsStore::open(&dir.join("bucket")).unwrap());
        let (d, s) = (dir.clone(), store.clone());
        let (kv, o, _) = tokio::task::spawn_blocking(move || node(&d, &s, "a", None)).await.unwrap();
        let t = Target { binding: "ROOMS".into(), id: id_from_name("ROOMS", "lobby"), name: None };
        o.call("shop", &t, req("/"), false).await;
        let cell = kv.open_cell("shop", &t.cell()).unwrap();
        let info = Info { id: "s".repeat(16), tags: vec![], attachment: "{}".into() };
        o.sockets.register("shop", &t, cell.epoch(), cell.clone(), info.clone(), vec![]).unwrap();
        // The client never reads.
        let (_client, server) = tokio::io::duplex(4096);
        assert!(o.attach(&info.id, server));
        let mut sent = 0;
        while o.sockets.count() == 1 && sent < 50 {
            let text = Some("x".repeat(1 << 20));
            let c = Command { id: info.id.clone(), text, binary: None, close: None, reason: None, attachment: None };
            o.sockets.command("shop", "ROOMS", &t.id, cell.epoch(), c).unwrap();
            sent += 1;
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert!((5..50).contains(&sent), "dropped after {sent} messages of 1 MB");
        assert!(!cell.pinned());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A node that can be paused: its app then takes nothing new. A request
    /// to `/slow` that it took ends when `finish` says so.
    #[derive(Default)]
    struct Pausable {
        paused: std::sync::atomic::AtomicBool,
        ran: AtomicUsize,
        finish: Arc<tokio::sync::Notify>,
    }

    impl Deliver for Arc<Pausable> {
        fn deliver(&self, _app: String, req: ObjReq) -> Delivered {
            if self.paused.load(Ordering::SeqCst) {
                let r = ObjResp { status: 503, headers: vec![(NOT_TAKEN.into(), "1".into())], body: "the node is paused".into() };
                return Box::pin(async { Ok(r) });
            }
            self.ran.fetch_add(1, Ordering::SeqCst);
            let finish = self.finish.clone();
            Box::pin(async move {
                if req.path == "/slow" {
                    finish.notified().await;
                }
                Ok(ObjResp { status: 200, headers: vec![], body: "from a".into() })
            })
        }
        fn ready(&self) -> bool {
            !self.paused.load(Ordering::SeqCst)
        }
    }

    struct Two {
        dir: std::path::PathBuf,
        store: Arc<dyn BlobStore>,
        a: Arc<Objects>,
        node_a: Arc<Pausable>,
        b: Arc<Objects>,
        seen_b: Arc<AtomicUsize>,
    }

    /// Node a, which can be paused and owns the object `t`, and node b.
    async fn two_nodes(name: &str, t: &Target) -> Two {
        let dir = tempfile_dir(name);
        let store: Arc<dyn BlobStore> = Arc::new(FsStore::open(&dir.join("bucket")).unwrap());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = format!("http://{}", listener.local_addr().unwrap());
        let (d, s) = (dir.clone(), store.clone());
        let ((kv_a, _, _), (_, b, seen_b)) =
            tokio::task::spawn_blocking(move || (node(&d, &s, "a", Some(addr)), node(&d, &s, "b", None))).await.unwrap();
        let (a, node_a) = (Arc::new(Objects::new(kv_a.clone(), Some("t".into()))), Arc::new(Pausable::default()));
        a.set_deliver(Arc::new(node_a.clone()));
        tokio::spawn(super::super::kv::peer::serve(listener, kv_a, Some(a.clone()), "t".into()));
        assert_eq!(a.call("shop", t, req("/"), false).await.status, 200);
        Two { dir, store, a, node_a, b, seen_b }
    }

    fn room() -> Target {
        Target { binding: "ROOMS".into(), id: id_from_name("ROOMS", "r"), name: None }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_paused_nodes_object_moves_to_another() {
        // Given an object with something stored, on a node that is then paused
        let n = two_nodes("paused", &room()).await;
        let a = n.a.clone();
        tokio::task::spawn_blocking(move || save(&a, "shop", &room(), 1, vec![Op::Put(b"n".to_vec(), 0, b"1".to_vec())])).await.unwrap().unwrap();
        n.node_a.paused.store(true, Ordering::SeqCst);
        // When another node gets a request for it
        let r = n.b.call("shop", &room(), req("/"), false).await;
        // Then it runs there, once, with what it stored
        assert_eq!((r.status, n.seen_b.load(Ordering::SeqCst)), (200, 1), "{}", String::from_utf8_lossy(&r.body));
        assert_eq!(n.node_a.ran.load(Ordering::SeqCst), 1);
        let b = n.b.clone();
        let stored = tokio::task::spawn_blocking(move || load(&b, "shop", &room(), 2).unwrap()).await.unwrap();
        assert_eq!(stored["entries"], serde_json::json!([["n", "1"]]));
        let _ = std::fs::remove_dir_all(n.dir);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_paused_node_finishes_what_an_object_works_on() {
        // Given a request an object still works on when its node is paused
        let n = two_nodes("paused-busy", &room()).await;
        let a = n.a.clone();
        let slow = tokio::spawn(async move { a.call("shop", &room(), req("/slow"), false).await });
        while n.node_a.ran.load(Ordering::SeqCst) < 2 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        n.node_a.paused.store(true, Ordering::SeqCst);
        // When another request comes, then the object stays
        assert_eq!(n.b.call("shop", &room(), req("/"), false).await.status, 503);
        let a = n.a.clone();
        tokio::task::spawn_blocking(move || save(&a, "shop", &room(), 1, vec![Op::Put(b"n".to_vec(), 0, b"1".to_vec())])).await.unwrap().unwrap();
        // And moves once that is done
        n.node_a.finish.notify_one();
        assert_eq!(slow.await.unwrap().status, 200);
        assert_eq!(n.b.call("shop", &room(), req("/"), false).await.status, 200);
        assert_eq!(n.seen_b.load(Ordering::SeqCst), 1);
        let _ = std::fs::remove_dir_all(n.dir);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_paused_nodes_alarms_fire_on_another() {
        // Given an alarm that is due on a paused node
        let n = two_nodes("paused-alarm", &room()).await;
        let (a, at) = (n.a.clone(), super::super::kv::now_ms() - 1);
        tokio::task::spawn_blocking(move || save(&a, "shop", &room(), 1, vec![Op::Alarm(at)])).await.unwrap().unwrap();
        n.node_a.paused.store(true, Ordering::SeqCst);
        // When that node's timer comes up, then it leaves the alarm alone
        n.a.fire("shop", "ROOMS", &room().id, at).await;
        let wake = super::super::alarms::wake_key("shop", "ROOMS", &room().id, at);
        assert!(n.store.exists(&wake).unwrap());
        // And another node fires it
        n.b.fire("shop", "ROOMS", &room().id, at).await;
        assert_eq!(n.seen_b.load(Ordering::SeqCst), 1);
        assert!(!n.store.exists(&wake).unwrap());
        let _ = std::fs::remove_dir_all(n.dir);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_failed_alarm_waits_for_its_next_try() {
        let dir = tempfile_dir("alarm-wait");
        let store: Arc<dyn BlobStore> = Arc::new(FsStore::open(&dir.join("bucket")).unwrap());
        let (d, s) = (dir.clone(), store.clone());
        let (kv, seeded, _) = tokio::task::spawn_blocking(move || node(&d, &s, "a", None)).await.unwrap();
        seeded.call("shop", &room(), req("/"), false).await;
        let at = super::super::kv::now_ms() - 1;
        tokio::task::spawn_blocking(move || save(&seeded, "shop", &room(), 1, vec![Op::Alarm(at)])).await.unwrap().unwrap();
        let fails = Arc::new(AtomicUsize::new(0));
        let o = Arc::new(Objects::new(kv, None));
        o.set_deliver(Arc::new(Broken(fails.clone())));
        // Given a handler that failed, when it is asked for again at once
        for _ in 0..5 {
            assert_eq!(o.call("shop", &room(), alarm_req(), false).await.status, 202);
        }
        // Then it isn't run before its wait is over, and one try is planned
        assert_eq!((fails.load(Ordering::SeqCst), o.alarms.len()), (1, 1));
        let _ = std::fs::remove_dir_all(dir);
    }

    fn tempfile_dir(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("objects-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }
}
