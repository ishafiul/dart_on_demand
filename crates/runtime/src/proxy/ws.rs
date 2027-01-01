//! WebSocket upgrades at the front door.
#![allow(clippy::result_large_err)] // error responses are the slow path, as in handler.rs
//!
//! The handshake goes to the app like any request, on a connection of its
//! own. Then one of two things:
//!
//! - **The app answers 101** (it serves the socket itself, e.g. with
//!   shelf_web_socket): the node passes bytes both ways until either side
//!   closes. The socket lives in the app, so the app stays awake while it
//!   is open.
//! - **The app hands the socket to a durable object**: it answers with
//!   `x-dod-websocket: <BINDING>` and `x-dod-websocket-name` (or `-id`). The
//!   node asks the object, wherever it runs, whether it accepts. If it does,
//!   the node completes the handshake and the socket is held by the runner
//!   on the object's owner node (hibernation: the app may sleep, see
//!   `platform::sockets`). On another node, this one relays the bytes.

use std::sync::atomic::Ordering;
use std::sync::Arc;

use bytes::Bytes;
use http_body_util::{BodyExt, Limited};
use hyper::body::Incoming;
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use percent_encoding::percent_decode_str;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;

use super::body::{text, InFlight, Own, Upload};
use super::conn::ConnCtx;
use super::handler::{enter, failed, limited, not_found, Fail, Next};
use super::reqlog::ReqLog;
use super::resolve::{app_name, valid_name};
use crate::node::Node;
use crate::router::{self, refused_by, Kind, Passed, Refusal, Via};
use crate::platform::objects::{id_from_name, valid_id, ObjReq, Target};
use crate::telemetry::log::{log, Event};
use crate::upstream::{connect_unix, Target as Upstream};

/// `Connection: upgrade` and `Upgrade: websocket`.
pub fn is_websocket<B>(req: &Request<B>) -> bool {
    let has = |name: &str, token: &str| {
        req.headers()
            .get_all(name)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .any(|v| v.split(',').any(|t| t.trim().eq_ignore_ascii_case(token)))
    };
    has("connection", "upgrade") && has("upgrade", "websocket")
}

/// Headers that describe the handshake itself, copied to the client's 101.
const HANDSHAKE: &[&str] = &["upgrade", "connection", "sec-websocket-accept", "sec-websocket-protocol", "sec-websocket-extensions"];

pub(crate) async fn handle(node: &Arc<Node>, ctx: &ConnCtx, mut req: Request<Incoming>, rl: &mut ReqLog, via: Option<Via>) -> Result<(String, Response<Own>), Fail> {
    let passed = via.is_some();
    let name = match via {
        Some(v) => Some(v.app),
        None => app_name(&req, || node.is_local(), |h| node.apps.catalog.by_domain(h)),
    };
    let Some(name) = name else {
        return Err(("-".into(), text(StatusCode::BAD_REQUEST, "no app selected\n")));
    };
    if !valid_name(&name) {
        return Err(("-".into(), text(StatusCode::BAD_REQUEST, "invalid app name\n")));
    }
    let Some(app) = ctx.app(&node.apps, &name) else { return Err((name.clone(), refused_by(not_found(node, &name), Refusal::Gone))) };
    let count = || app.counters.requests.fetch_add(1, Ordering::Relaxed);
    let share = !passed && node.router.on();
    if !passed && !share {
        count();
    }
    rl.known(node.apps.catalog.request_rules(&name));
    rl.note = "websocket".into();
    if node.apps.catalog.site(&name).is_some_and(|s| s.only) {
        rl.note = "websocket to a static site".into();
        return Err((name, text(StatusCode::NOT_FOUND, "a static site has no WebSockets\n")));
    }
    if !passed {
        if let Some(resp) = limited(&app, rl) {
            if share {
                count();
            }
            return Err((name, resp));
        }
    }
    let Some(key) = req.headers().get("sec-websocket-key").map(|k| k.as_bytes().to_vec()) else {
        return Err((name, text(StatusCode::BAD_REQUEST, "a WebSocket handshake needs Sec-WebSocket-Key\n")));
    };
    // What the object needs to see of the client's request.
    let path = req.uri().path_and_query().map(|p| p.to_string()).unwrap_or_else(|| "/".into());
    let headers: Vec<(String, String)> =
        req.headers().iter().filter_map(|(k, v)| Some((k.to_string(), v.to_str().ok()?.to_string()))).collect();
    let client = hyper::upgrade::on(&mut req);
    let mut req = req.map(|b| Upload::new(b).0);
    let limit = rl.rules.request_timeout.unwrap_or(node.cfg.request_timeout);

    // The node that suits it best, and the next one as long as no app saw it.
    let (mut next, mut there) = (Next::default(), None);
    let (instance, _cold, _) = loop {
        if !share {
            let e = enter(node, &app, false, rl).await?;
            if passed {
                count();
            }
            break e;
        }
        let Some(t) = next.pick(node, &app, Kind::Socket, rl) else {
            count();
            return Err((name, next.give_up(&app, rl)));
        };
        if router::is_here(node, &t.id) {
            match enter(node, &app, false, rl).await {
                Ok(e) => {
                    count();
                    there = Some(t);
                    break e;
                }
                Err((_, resp)) => next.refused(node, &app, &t.id, resp, std::mem::take(&mut rl.note)),
            }
            continue;
        }
        match router::pass(node, &t.id, &name, rl.client, req, limit).await {
            Passed::Answer(mut resp, kept) => {
                rl.elsewhere = true;
                if resp.status() == StatusCode::SWITCHING_PROTOCOLS {
                    let other = hyper::upgrade::on(&mut resp);
                    tokio::spawn(router::tunnel(node.clone(), t, client, other));
                    return Ok((name, resp.map(|_| Own::empty())));
                }
                let (parts, body) = resp.into_parts();
                let body = Limited::new(body, 1 << 20).collect().await.map(|b| b.to_bytes());
                if body.is_ok() {
                    kept.give_back();
                }
                return Ok((name, Response::from_parts(parts, Own::from(body.unwrap_or_default()))));
            }
            Passed::Not(said, back) => {
                req = *back;
                next.not(node, &app, &t.id, said);
            }
            Passed::Broken(e) | Passed::Unread(e) => {
                count();
                return Err((name, failed(node, app.name(), "didn't answer", &e, rl)));
            }
        }
    };
    let in_flight = InFlight(app.clone(), instance.clone());
    let sent = tokio::time::timeout(limit, send(&instance.pool.target, req)).await;
    let mut resp = match sent {
        Ok(Ok(r)) => r,
        Ok(Err(e)) => return Err((name, failed(node, app.name(), "didn't answer", &e.to_string(), rl))),
        Err(_) => return Err((name, text(StatusCode::GATEWAY_TIMEOUT, format!("app '{}' timed out\n", app.name())))),
    };

    // 1. The app serves the socket itself.
    if resp.status() == StatusCode::SWITCHING_PROTOCOLS {
        let mut out = Response::builder().status(StatusCode::SWITCHING_PROTOCOLS);
        for (k, v) in resp.headers() {
            if HANDSHAKE.contains(&k.as_str()) {
                out = out.header(k, v);
            }
        }
        let upstream = hyper::upgrade::on(&mut resp);
        let label = name.clone();
        let (counted, at) = (app.clone(), instance.clone());
        tokio::spawn(async move {
            // Held until the socket closes: the app stays awake meanwhile.
            let _awake = (in_flight, there);
            counted.socket(&at, true);
            if let (Ok(c), Ok(a)) = (client.await, upstream.await) {
                let _ = tokio::io::copy_bidirectional(&mut TokioIo::new(c), &mut TokioIo::new(a)).await;
            }
            counted.socket(&at, false);
            log(Event::Info, &label, "websocket closed");
        });
        return Ok((name, out.body(Own::empty()).unwrap()));
    }

    // 2. The app hands the socket to a durable object.
    let handoff = resp.headers().get("x-dod-websocket").and_then(|v| v.to_str().ok()).map(str::to_string);
    let Some(binding) = handoff else {
        // A refusal (404, 401, ...): passed on as it is.
        let (parts, body) = resp.into_parts();
        let body = Limited::new(body, 1 << 20).collect().await.map(|b| b.to_bytes()).unwrap_or_default();
        return Ok((name, Response::from_parts(parts, Own::from(body))));
    };
    let get = |n: &str| resp.headers().get(n).and_then(|v| v.to_str().ok()).map(str::to_string);
    let app_protocol = get("sec-websocket-protocol");
    let (obj_name, obj_id) = (get("x-dod-websocket-name"), get("x-dod-websocket-id"));
    drop(resp);
    // The app is done with it: it may sleep while the socket stays open.
    drop(in_flight);
    if !instance.spec.objects.contains(&binding) {
        let msg = format!("the app handed a WebSocket to {binding:?}, which isn't in its [[durable_objects]]\n");
        return Err((name, text(StatusCode::INTERNAL_SERVER_ERROR, msg)));
    }
    let target = match (obj_name, obj_id) {
        (Some(n), _) => {
            let n = percent_decode_str(&n).decode_utf8_lossy().into_owned();
            Target { id: id_from_name(&binding, &n), binding, name: Some(n) }
        }
        (None, Some(id)) if valid_id(&id) => Target { binding, id, name: None },
        _ => return Err((name, text(StatusCode::INTERNAL_SERVER_ERROR, "x-dod-websocket needs x-dod-websocket-name or -id\n"))),
    };
    let offered = offered(&headers);
    let objects = node.supervisor.platform.objects.clone();
    let ask = ObjReq {
        method: "GET".into(),
        path,
        headers,
        body: Bytes::new(),
        trusted: vec![("x-dod-ws-request".into(), "1".into())],
    };
    let r = objects.call(&name, &target, ask, false).await;
    let sid = r.header("x-dod-ws-id").map(str::to_string);
    let (Some(sid), 200) = (sid, r.status) else {
        // The object refused (or couldn't be reached): its answer goes back.
        return Ok((name, crate::platform::objects::respond(r).map(Own::from)));
    };
    let owner = r.header("x-dod-ws-node").unwrap_or_default().to_string();
    let addr = r.header("x-dod-ws-addr").map(str::to_string);
    // The object's pick, else the app's.
    let picks = [r.header("x-dod-ws-protocol"), app_protocol.as_deref()];
    let protocol = picks.into_iter().flatten().find(|p| offered.iter().any(|o| o == p)).map(str::to_string);
    let here = owner == node.supervisor.platform.kv.node();
    let label = name.clone();
    tokio::spawn(async move {
        let Ok(c) = client.await else { return };
        let io = TokioIo::new(c);
        if here {
            objects.attach(&sid, io);
        } else if let Some(addr) = addr {
            if let Err(e) = objects.tunnel(&addr, &sid, io).await {
                log(Event::Warn, &label, format!("websocket to node {owner}: {e}"));
            }
        }
    });
    let accept = derive_accept_key(&key);
    let mut out = Response::builder()
        .status(StatusCode::SWITCHING_PROTOCOLS)
        .header("connection", "upgrade")
        .header("upgrade", "websocket")
        .header("sec-websocket-accept", accept);
    // Browsers close a socket whose answer names none of those they offered.
    if let Some(p) = protocol {
        out = out.header("sec-websocket-protocol", p);
    }
    Ok((name, out.body(Own::empty()).unwrap()))
}

/// The subprotocols the client offered (`Sec-WebSocket-Protocol`, which may
/// come more than once).
fn offered(headers: &[(String, String)]) -> Vec<String> {
    let all = headers.iter().filter(|(k, _)| k == "sec-websocket-protocol");
    all.flat_map(|(_, v)| v.split(',')).map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect()
}

/// Sends the handshake to the app on a connection of its own (it may become
/// the socket), never a pooled one.
async fn send(target: &Upstream, req: Request<Upload>) -> Result<Response<Incoming>, String> {
    async fn over<S>(stream: S, req: Request<Upload>) -> Result<Response<Incoming>, String>
    where
        S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
    {
        let (mut s, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream)).await.map_err(|e| e.to_string())?;
        tokio::spawn(conn.with_upgrades());
        s.send_request(req).await.map_err(|e| e.to_string())
    }
    match target {
        Upstream::Unix(p) => over(connect_unix(p).await.map_err(|e| e.to_string())?, req).await,
        Upstream::Tcp(a) => over(TcpStream::connect(a).await.map_err(|e| e.to_string())?, req).await,
    }
}
