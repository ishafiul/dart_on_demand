//! The other end: what a node answers to one that shares visitors' requests
//! with it. Only the encrypted link between nodes leads here, so its headers
//! can be believed.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use bytes::Bytes;
use futures_util::FutureExt;
use hyper::body::Incoming;
use hyper::header::HeaderValue;
use hyper::{Request, Response, StatusCode};

use super::choose::{AppLoad, Load};
use super::{Refusal, APP, CLIENT, REFUSED, TICKET};
use crate::apps::{App, Instance};
use crate::node::Node;
use crate::platform::kv::peer::{Front, FRONT};
use crate::platform::link::{whole, Body};
use crate::proxy::body::{InFlight, Own};
use crate::proxy::conn::ConnCtx;
use crate::proxy::handler;

/// A place kept for a request is given up after this long.
const KEEP_PLACE: Duration = Duration::from_secs(10);

/// What the node that took a visitor's request says about it.
pub(crate) struct Via {
    pub app: String,
    pub client: Option<IpAddr>,
    /// The process it has a place in.
    pub place: Option<Place>,
}

pub(crate) struct Place {
    pub instance: Arc<Instance>,
    pub cold: bool,
    /// Requests it had already.
    pub before: usize,
    pub in_flight: InFlight,
}

impl Place {
    /// For a request that `handler::enter` let in.
    pub fn new(app: &Arc<App>, (instance, cold, before): (Arc<Instance>, bool, usize)) -> Place {
        let in_flight = InFlight(app.clone(), instance.clone());
        Place { instance, cold, before, in_flight }
    }
}

/// Places kept for requests whose bodies are on their way, by ticket.
#[derive(Default)]
pub(super) struct Places(Mutex<HashMap<String, Place>>);

/// Marks the node's own answer to a request no app has seen.
#[derive(Clone, Copy)]
struct Mark(Refusal);

/// Notes on `resp` that no app saw the request, and why.
pub(crate) fn refused_by<B>(mut resp: Response<B>, why: Refusal) -> Response<B> {
    resp.extensions_mut().insert(Mark(why));
    resp
}

/// Why no app saw the request that `resp` answers.
pub(crate) fn why<B>(resp: &Response<B>) -> Option<Refusal> {
    resp.extensions().get::<Mark>().map(|m| m.0)
}

fn text_of(h: &hyper::HeaderMap, name: &str) -> Option<String> {
    Some(h.get(name)?.to_str().ok()?.to_string())
}

/// Answers on one connection from another node.
pub(super) fn front(node: Weak<Node>) -> Front {
    let ctx = Arc::new(ConnCtx::default());
    Arc::new(move |req| {
        let (node, ctx) = (node.upgrade(), ctx.clone());
        async move {
            match node {
                Some(n) => answer(n, ctx, req).await,
                None => status(StatusCode::SERVICE_UNAVAILABLE),
            }
        }
        .boxed()
    })
}

fn status(s: StatusCode) -> Response<Body> {
    let mut r = Response::new(whole(Bytes::new()));
    *r.status_mut() = s;
    r
}

async fn answer(node: Arc<Node>, ctx: Arc<ConnCtx>, req: Request<Incoming>) -> Response<Body> {
    let what = text_of(req.headers(), FRONT).unwrap_or_default();
    if what == "load" {
        return Response::new(whole(Bytes::from(serde_json::to_vec(&load(&node)).unwrap_or_default())));
    }
    let app = text_of(req.headers(), APP).unwrap_or_default();
    if !crate::catalog::valid_name(&app) {
        return status(StatusCode::BAD_REQUEST);
    }
    let client = text_of(req.headers(), CLIENT).and_then(|c| c.parse().ok());
    match what.as_str() {
        "app" => {
            let place = text_of(req.headers(), TICKET).map(|t| node.router.places.0.lock().unwrap().remove(&t));
            if let Some(None) = place {
                return marked(status(StatusCode::SERVICE_UNAVAILABLE), Refusal::Stopping);
            }
            let via = Via { app, client, place: place.flatten() };
            let resp = handler::handle_passed(node, ctx, req, via).await;
            let why = why(&resp);
            let mut resp = resp.map(|b| http_body_util::BodyExt::boxed_unsync(http_body_util::BodyExt::map_err(b, Into::into)));
            // Its app may not say that it didn't see a request.
            resp.headers_mut().remove(REFUSED);
            match why {
                Some(w) => marked(resp, w),
                None => resp,
            }
        }
        "place" | "start" => {
            let Some(a) = node.apps.get(&app) else { return marked(status(StatusCode::NOT_FOUND), Refusal::Gone) };
            match handler::place(&node, &a).await {
                Ok(p) if what == "place" => {
                    let ticket = crate::proxy::reqlog::unique_id();
                    node.router.places.0.lock().unwrap().insert(ticket.clone(), p);
                    let mut r = status(StatusCode::OK);
                    r.headers_mut().insert(TICKET, HeaderValue::from_str(&ticket).expect("hex"));
                    tokio::spawn(async move {
                        tokio::time::sleep(KEEP_PLACE).await;
                        node.router.places.0.lock().unwrap().remove(&ticket);
                    });
                    r
                }
                Ok(_) => status(StatusCode::OK),
                Err(resp) => {
                    let w = why(&resp).unwrap_or(Refusal::Failed);
                    marked(resp.map(|b: Own| http_body_util::BodyExt::boxed_unsync(http_body_util::BodyExt::map_err(b, Into::into))), w)
                }
            }
        }
        _ => status(StatusCode::NOT_FOUND),
    }
}

fn marked(mut r: Response<Body>, why: Refusal) -> Response<Body> {
    r.headers_mut().insert(REFUSED, HeaderValue::from_static(why.name()));
    r
}

/// How this node is now.
pub(super) fn load(node: &Node) -> Load {
    let s = &node.supervisor;
    let apps = node.apps.all();
    Load {
        stopping: s.stopping.load(Ordering::SeqCst),
        paused: s.paused.load(Ordering::SeqCst),
        target: node.built.target.clone(),
        dart: node.built.dart.clone(),
        cpu: s.machine_cpu.load(Ordering::Relaxed) as f32,
        memory: memory_used(),
        max_in_flight: node.cfg.max_in_flight,
        apps: apps.iter().filter_map(|a| Some((a.name().to_string(), app_load(node, a)?))).collect(),
    }
}

fn app_load(node: &Node, app: &App) -> Option<AppLoad> {
    let open = app.instances();
    let first = open.first()?;
    let limit = first.spec.max_in_flight.unwrap_or(node.cfg.max_in_flight);
    let work = *app.work.lock().unwrap();
    Some(AppLoad {
        copies: open.len(),
        busy: open.iter().map(|i| i.requests_of(i.requests())).sum(),
        sockets: app.counters.ws_open.load(Ordering::Relaxed) as usize,
        places: limit * open.len(),
        // Before its first look: as if it couldn't grow, and not busy.
        copies_most: work.copies_most.max(open.len()),
        cpu: work.cpu,
        per_copy: if work.per_copy > 0.0 { work.per_copy } else { 1.0 },
    })
}

/// Percent of the machine's memory in use.
fn memory_used() -> f32 {
    let mut sys = sysinfo::System::new();
    sys.refresh_memory();
    match sys.total_memory() {
        0 => 0.0,
        all => 100.0 - sys.available_memory() as f32 / all as f32 * 100.0,
    }
}
