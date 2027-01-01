//! One request: find the app, enter a running instance, forward, stream back.
#![allow(clippy::result_large_err)] // error responses are the slow path

use std::convert::Infallible;
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use http_body_util::Either;
use hyper::body::Incoming;
use hyper::{Request, Response, StatusCode};
use store::settings::lower;
use tokio::time::Instant;

use super::body::{text, AppBody, Hold, InFlight, Own, RespBody, Served, Upload};
use super::conn::ConnCtx;
use super::forward::{forward, FwdErr};
use super::reqlog::{Measured, ReqLog};
use super::resolve::{app_name, host_of, valid_name};
use crate::apps::app::now_ms;
use crate::apps::supervisor::Ensured;
use crate::apps::{App, Instance};
use crate::node::Node;
use crate::router::{self, refused_by, why, Kind, Passed, Place, Refusal, Relay, Via};
use crate::telemetry::procstat::sample;

/// `application/json`, without parameters such as `; charset=utf-8`.
fn content_type(h: &hyper::HeaderMap) -> Option<String> {
    let v = h.get(hyper::header::CONTENT_TYPE)?.to_str().ok()?;
    Some(v.split(';').next().unwrap_or(v).trim().chars().take(100).collect())
}

/// Drops `x-dod-*` headers a client sent: only the node sets those, so an app
/// can trust them (`x-dod-cron` marks a `[[cron]]` run).
fn drop_node_headers(h: &mut hyper::HeaderMap) {
    let ours: Vec<_> = h.keys().filter(|k| k.as_str().starts_with("x-dod-")).cloned().collect();
    for k in ours {
        h.remove(k);
    }
}

/// A visitor's request.
pub async fn handle(node: Arc<Node>, ctx: Arc<ConnCtx>, mut req: Request<Incoming>) -> Result<Response<RespBody>, Infallible> {
    drop_node_headers(req.headers_mut());
    let client = ctx.peer.map(|p| node.cfg.trusted_proxies.client(p.ip(), req.headers()));
    Ok(answer(node, ctx, req, client, None).await)
}

/// A visitor's request that another node passes on. That one did what comes
/// before the app (rate limits, static files, the app's bandwidth).
pub(crate) async fn handle_passed(node: Arc<Node>, ctx: Arc<ConnCtx>, mut req: Request<Incoming>, via: Via) -> Response<RespBody> {
    drop_node_headers(req.headers_mut());
    let client = via.client;
    answer(node, ctx, req, client, Some(via)).await
}

async fn answer(node: Arc<Node>, ctx: Arc<ConnCtx>, req: Request<Incoming>, client: Option<std::net::IpAddr>, via: Option<Via>) -> Response<RespBody> {
    let passed = via.is_some();
    let mut rl = ReqLog::new(node.cfg.req_log, &req, client);
    if super::ws::is_websocket(&req) {
        let (app, resp) = match super::ws::handle(&node, &ctx, req, &mut rl, via).await {
            Ok(ok) => ok,
            Err(fail) => fail,
        };
        rl.status = resp.status().as_u16();
        // Whoever passed it on tries elsewhere, or logs it.
        if !(passed && why(&resp).is_some()) {
            rl.write(&app);
        }
        return resp.map(Either::Left);
    }
    match route(&node, &ctx, req, &mut rl, via).await {
        // Logged and counted where it ran.
        Ok(Ran::There(resp)) => resp.map(|b| Either::Right(Either::Right(Either::Right(b)))),
        Ok(Ran::Here(ok)) => {
            rl.status = ok.parts.status.as_u16();
            rl.content_type = content_type(&ok.parts.headers);
            if let Some(h) = rl.headers.as_mut() {
                h.response = crate::telemetry::recent::headers(&ok.parts.headers);
            }
            let hold = Hold::new(bandwidth(&node, &rl).filter(|_| !passed));
            let body = AppBody {
                inner: ok.body,
                ended: false,
                conn: Some((ok.conn, ok.instance)),
                ctx,
                log: rl,
                in_flight: ok.in_flight,
                hold,
                _there: ok.there,
            };
            Response::from_parts(ok.parts, Either::Right(Either::Left(body)))
        }
        Err((_, resp)) if passed && why(&resp).is_some() => resp.map(Either::Left),
        Err((app, resp)) => {
            rl.status = resp.status().as_u16();
            rl.content_type = content_type(resp.headers());
            rl.response_bytes = hyper::body::Body::size_hint(resp.body()).exact().unwrap_or(0);
            if let Some(h) = rl.headers.as_mut() {
                h.response = crate::telemetry::recent::headers(resp.headers());
            }
            let rate = bandwidth(&node, &rl).filter(|_| !passed);
            let counted = rate.is_some() || matches!(resp.body(), Own::File(_));
            match ctx.app(&node.apps, &app).filter(|_| counted) {
                Some(app) => {
                    rl.response_bytes = 0;
                    let hold = Hold::new(rate);
                    resp.map(|inner| Either::Right(Either::Right(Either::Left(Served { inner, piece: Bytes::new(), app, hold, log: rl }))))
                }
                None => {
                    rl.write(&app);
                    resp.map(Either::Left)
                }
            }
        }
    }
}

/// The bytes a second the request's app may send, by its settings and the
/// operator's maximum.
fn bandwidth(node: &Node, rl: &ReqLog) -> Option<u64> {
    lower(rl.rules.bandwidth, node.cfg.maximums.bandwidth)
}

/// The app's response head; its body still streams from the app.
struct Forwarded {
    parts: hyper::http::response::Parts,
    body: Incoming,
    conn: crate::upstream::Conn,
    instance: Arc<Instance>,
    in_flight: InFlight,
    /// Counted by the router, when requests are shared.
    there: Option<router::There>,
}

/// What answers a request: the app here, or another node.
#[allow(clippy::large_enum_variant)]
enum Ran {
    Here(Forwarded),
    There(Response<Relay>),
}

/// A response the node makes itself (an error, or a static file), and the
/// app label for its log line.
pub(super) type Fail = (String, Response<Own>);

/// The apps are listed only on a node for local use: a server doesn't tell
/// visitors what else it runs.
pub(super) fn not_found(node: &Node, name: &str) -> Response<Own> {
    if !node.is_local() {
        return text(StatusCode::NOT_FOUND, format!("app '{name}' not found\n"));
    }
    text(
        StatusCode::NOT_FOUND,
        match node.cfg.bucket {
            Some(_) => format!("app '{name}' not found\navailable: {:?}\n", node.apps.available()),
            None => format!(
                "app '{name}' not found ({}/{name}.aot)\navailable: {:?}\n",
                node.apps.catalog.describe(),
                node.apps.available()
            ),
        },
    )
}

/// 502 for an app that couldn't answer. Why goes into the request's log
/// line, for the app's team; the visitor is told only on a node for local
/// use, since it can hold paths, settings and output of the server.
pub(super) fn failed(node: &Node, app: &str, what: &str, why: &str, rl: &mut ReqLog) -> Response<Own> {
    rl.note = format!("{what}: {}", why.chars().take(500).collect::<String>());
    let body = match node.is_local() {
        true => format!("app '{app}' {what}: {why}\n"),
        false => format!("app '{app}' {what}\n"),
    };
    text(StatusCode::BAD_GATEWAY, body)
}

async fn route(node: &Arc<Node>, ctx: &ConnCtx, req: Request<Incoming>, rl: &mut ReqLog, via: Option<Via>) -> Result<Ran, Fail> {
    let name = match &via {
        Some(v) => Some(v.app.clone()),
        None => app_name(&req, || node.is_local(), |h| node.apps.catalog.by_domain(h)),
    };
    let Some(name) = name else {
        rl.note = "no app selected".into();
        let msg = match node.is_local() {
            true => format!(
                "no app selected. Use Host: <app>.localhost or header x-app: <app>\navailable: {:?}\n",
                node.apps.available()
            ),
            false => "no app at this address\n".to_string(),
        };
        return Err(("-".into(), text(StatusCode::BAD_REQUEST, msg)));
    };
    let name = name.as_str();
    if !valid_name(name) {
        rl.note = format!("invalid app name {name:?}");
        return Err((name.chars().take(64).collect(), text(StatusCode::BAD_REQUEST, "invalid app name\n")));
    }
    let Some(app) = ctx.app(&node.apps, name) else {
        rl.note = "no such app".into();
        return Err((name.to_string(), refused_by(not_found(node, name), Refusal::Gone)));
    };
    rl.known(node.apps.catalog.request_rules(name));
    let count = || app.counters.requests.fetch_add(1, Ordering::Relaxed);
    if let Some(v) = via {
        return passed_on(node, ctx, &app, req, rl, v.place).await;
    }
    let share = node.router.on();
    if !share {
        count();
    }
    let before = before_the_app(node, &app, &req, rl).await;
    if let Some(resp) = before {
        if share {
            count();
        }
        return Err((name.to_string(), resp));
    }
    let began = Instant::now();
    let (parts, body) = req.into_parts();
    let (body, uploaded) = Upload::new(body);
    let req = Request::from_parts(parts, body);
    if share {
        return shared(node, ctx, &app, req, uploaded, began, rl).await;
    }
    let entered = enter(node, &app, false, rl).await?;
    run(node, ctx, &app, Place::new(&app, entered), req, uploaded, began, rl).await.map(Ran::Here)
}

/// What the node answers itself, without the app: a redirect to its main
/// domain, a static file, or that it's over its rate limit.
async fn before_the_app(node: &Node, app: &Arc<App>, req: &Request<Incoming>, rl: &mut ReqLog) -> Option<Response<Own>> {
    let name = app.name();
    if let Some(resp) = to_main_domain(node, name, req) {
        rl.note = "to its main address".into();
        return Some(resp);
    }
    if let Some(site) = node.apps.catalog.site(name) {
        if let Some(resp) = super::assets::serve(node, name, &site, req, rl).await {
            return Some(resp);
        }
        if site.only {
            return Some(super::assets::missing(node, name, &site, req, rl).await);
        }
    }
    limited(app, rl)
}

/// A request that another node passes on: counted only if it gets to the app.
async fn passed_on(node: &Node, ctx: &ConnCtx, app: &Arc<App>, req: Request<Incoming>, rl: &mut ReqLog, place: Option<Place>) -> Result<Ran, Fail> {
    let place = match place {
        Some(p) => p,
        None => Place::new(app, enter(node, app, false, rl).await?),
    };
    app.counters.requests.fetch_add(1, Ordering::Relaxed);
    let began = Instant::now();
    let (parts, body) = req.into_parts();
    let (body, uploaded) = Upload::new(body);
    run(node, ctx, app, place, Request::from_parts(parts, body), uploaded, began, rl).await.map(Ran::Here)
}

/// A place in the app for another node's request, whose body comes later.
pub(crate) async fn place(node: &Node, app: &Arc<App>) -> Result<Place, Response<Own>> {
    let req = Request::new(());
    let mut rl = ReqLog::new(crate::config::ReqLogLevel::Off, &req, None);
    enter(node, app, false, &mut rl).await.map(|e| Place::new(app, e)).map_err(|(_, resp)| resp)
}

/// Runs the request on the node that suits it best (see [`router`]), and on
/// the next one as long as no app has seen it.
async fn shared(node: &Arc<Node>, ctx: &ConnCtx, app: &Arc<App>, mut req: Request<Upload>, uploaded: Option<Arc<AtomicU64>>, began: Instant, rl: &mut ReqLog) -> Result<Ran, Fail> {
    let limit = rl.rules.request_timeout.unwrap_or(node.cfg.request_timeout);
    let count = || app.counters.requests.fetch_add(1, Ordering::Relaxed);
    let mut next = Next::default();
    while let Some(there) = next.pick(node, app, Kind::Request, rl) {
        if router::is_here(node, &there.id) {
            match enter(node, app, false, rl).await {
                Ok(e) => {
                    count();
                    let mut ran = run(node, ctx, app, Place::new(app, e), req, uploaded, began, rl).await?;
                    ran.there = Some(there);
                    return Ok(Ran::Here(ran));
                }
                Err((_, resp)) => next.refused(node, app, &there.id, resp, std::mem::take(&mut rl.note)),
            }
            continue;
        }
        match router::pass(node, &there.id, app.name(), rl.client, req, limit).await {
            Passed::Answer(resp, kept) => {
                let hold = Hold::new(bandwidth(node, rl));
                return Ok(Ran::There(resp.map(|b| Relay::new(node, there, app.clone(), b, kept, hold))));
            }
            Passed::Not(said, back) => {
                req = *back;
                next.not(node, app, &there.id, said);
            }
            Passed::Broken(e) => {
                count();
                return Err((app.name().to_string(), failed(node, app.name(), "didn't answer", &e, rl)));
            }
            Passed::Unread(e) => {
                count();
                rl.note = format!("its body: {e}");
                return Err((app.name().to_string(), text(StatusCode::BAD_REQUEST, "the request's body didn't arrive\n")));
            }
        }
    }
    count();
    Err((app.name().to_string(), next.give_up(app, rl)))
}

/// The nodes a request was offered to.
#[derive(Default)]
pub(super) struct Next {
    tried: Vec<router::Id>,
    failed: usize,
    /// The last answer that wasn't an app's, and why for the log.
    said: Option<(Refusal, Response<Own>, String)>,
}

impl Next {
    pub(super) fn pick(&self, node: &Arc<Node>, app: &App, kind: Kind, rl: &ReqLog) -> Option<router::There> {
        // An app that starts on neither of two nodes won't on a third.
        if self.failed >= 2 {
            return None;
        }
        router::pick(node, app.name(), kind, rl.rules.max_nodes, &self.tried)
    }

    pub(super) fn refused(&mut self, node: &Node, app: &App, id: &router::Id, resp: Response<Own>, note: String) {
        let why = why(&resp).unwrap_or(Refusal::Failed);
        router::refused(node, app.name(), id, why);
        self.tried.push(id.clone());
        self.failed += usize::from(why == Refusal::Failed);
        // Full says more to a visitor than paused, and what broke the most.
        let weight = |r: Refusal| match r {
            Refusal::Failed => 3,
            Refusal::Full => 2,
            _ => 1,
        };
        if self.said.as_ref().is_none_or(|(r, _, _)| weight(why) >= weight(*r)) {
            self.said = Some((why, resp, note));
        }
    }

    pub(super) fn not(&mut self, node: &Node, app: &App, id: &router::Id, said: Option<(Refusal, Response<Own>)>) {
        match said {
            Some((why, resp)) => self.refused(node, app, id, refused_by(resp, why), format!("another machine: {}", why.name())),
            None => self.tried.push(id.clone()),
        }
    }

    /// The answer when no node took the request.
    pub(super) fn give_up(self, app: &App, rl: &mut ReqLog) -> Response<Own> {
        let Some((why, resp, note)) = self.said else {
            rl.note = "no machine can take it now".into();
            let mut resp = text(StatusCode::SERVICE_UNAVAILABLE, "no server can take this request now, try again\n");
            resp.headers_mut().insert(hyper::header::RETRY_AFTER, hyper::header::HeaderValue::from_static("5"));
            return resp;
        };
        if why == Refusal::Full && self.tried.len() > 1 {
            app.counters.shed.fetch_add(1, Ordering::Relaxed);
        }
        rl.note = note;
        resp
    }
}

/// Runs the request in the app on this node, where it has its `place`.
#[allow(clippy::too_many_arguments)]
async fn run(node: &Node, ctx: &ConnCtx, app: &Arc<App>, place: Place, mut req: Request<Upload>, uploaded: Option<Arc<AtomicU64>>, began: Instant, rl: &mut ReqLog) -> Result<Forwarded, Fail> {
    let limit = rl.rules.request_timeout.unwrap_or(node.cfg.request_timeout);
    let mut place = Some(place);
    loop {
        let retried = place.is_none();
        let Place { instance, cold, before, in_flight } = match place.take() {
            Some(p) => p,
            None => Place::new(app, enter(node, app, true, rl).await?),
        };
        measure(rl, app, &instance, before);
        if cold {
            rl.note = "cold start".into();
            rl.cold = true;
        }

        match in_time(forward(ctx, &instance, req), began, limit, uploaded.as_deref()).await {
            Some(Ok((resp, conn))) => {
                let (parts, body) = resp.into_parts();
                return Ok(Forwarded { parts, body, conn, instance, in_flight, there: None });
            }
            // Could not connect, and the request was not sent: the process may
            // have died. Check it (and restart) once via the supervisor.
            Some(Err(FwdErr::Connect(_, r))) if !retried => {
                drop(in_flight);
                req = *r;
            }
            Some(Err(FwdErr::Connect(e, _))) | Some(Err(FwdErr::Other(e))) => {
                drop(in_flight);
                rl.proc = None;
                return Err((app.name().to_string(), failed(node, app.name(), "didn't answer", &e, rl)));
            }
            None => {
                drop(in_flight);
                rl.proc = None;
                rl.note = format!("no response within {limit:?}");
                let body = format!("app '{}' timed out\n", app.name());
                return Err((app.name().to_string(), text(StatusCode::GATEWAY_TIMEOUT, body)));
            }
        }
    }
}

/// The longest one request may take to arrive.
const UPLOAD_MOST: Duration = Duration::from_secs(3600);

/// `answer`, if it comes within `limit` of the request: from when it `began`,
/// or, with a body, from when the last part of that went on to the app. So a
/// slow upload has the time it needs, while one that stands still doesn't.
async fn in_time<T>(answer: impl Future<Output = T>, began: Instant, limit: Duration, uploaded: Option<&AtomicU64>) -> Option<T> {
    let mut answer = std::pin::pin!(answer);
    let mut deadline = began + limit;
    loop {
        if let Ok(t) = tokio::time::timeout_at(deadline, &mut answer).await {
            return Some(t);
        }
        let since = Duration::from_millis(now_ms().saturating_sub(uploaded?.load(Ordering::Relaxed)));
        if since >= limit || began.elapsed() >= UPLOAD_MOST {
            return None;
        }
        deadline = Instant::now() + (limit - since);
    }
}

/// A redirect to the app's main domain, if it has one and the request came to
/// another of its addresses. The method and body stay (308). Browsers keep it
/// for ten minutes only, so another main domain can be picked later.
fn to_main_domain<B>(node: &Node, name: &str, req: &Request<B>) -> Option<Response<Own>> {
    let main = node.apps.catalog.main_domain(name)?;
    if host_of(req)? == main || (node.is_local() && req.headers().contains_key("x-app")) {
        return None;
    }
    let to = node.app_urls.read().unwrap().for_domain(&main).url;
    let path = req.uri().path_and_query().map_or("/", |p| p.as_str());
    // `OPTIONS *` and the like have no path to go to.
    let to = hyper::header::HeaderValue::from_str(&format!("{to}{}", if path.starts_with('/') { path } else { "/" })).ok()?;
    let mut resp = text(StatusCode::PERMANENT_REDIRECT, String::new());
    resp.headers_mut().insert(hyper::header::LOCATION, to);
    resp.headers_mut().insert(hyper::header::CACHE_CONTROL, hyper::header::HeaderValue::from_static("max-age=600"));
    Some(resp)
}

/// Counts the request against the app's `[rate_limit]`. Some: it's over, and
/// this is the answer; the app isn't woken.
pub(super) fn limited(app: &App, rl: &mut ReqLog) -> Option<Response<Own>> {
    let rules = &rl.rules.rate_limit;
    if *rules == Default::default() {
        return None;
    }
    let over = app.rate.take(rules, rl.client, crate::apps::app::now_ns()).err()?;
    rl.note = format!("over the rate limit of the {}", over.whose);
    let mut resp = text(StatusCode::TOO_MANY_REQUESTS, "too many requests, try again later\n");
    // Whole seconds, rounded up.
    let secs = over.retry.as_secs_f64().ceil() as u64;
    resp.headers_mut().insert(hyper::header::RETRY_AFTER, secs.max(1).into());
    Some(resp)
}

/// Enters a running instance: lock-free if one runs, else via the supervisor
/// (start, or restart after a crash). `force_check` skips the fast path.
pub(super) async fn enter(node: &Node, app: &Arc<App>, force_check: bool, rl: &mut ReqLog) -> Result<(Arc<Instance>, bool, usize), Fail> {
    if !force_check {
        if let Some((i, before)) = app.try_enter() {
            return shed(node, app, i, false, before, rl);
        }
    }
    match node.supervisor.ensure_running(app, &node.apps).await {
        Ensured::Ready { instance, cold, before } => shed(node, app, instance, cold, before, rl),
        Ensured::Gone => {
            node.apps.forget(app);
            rl.note = "no such app".into();
            Err((app.name().to_string(), refused_by(not_found(node, app.name()), Refusal::Gone)))
        }
        Ensured::Stopping => {
            rl.note = "node stopping".into();
            let body = "the server is restarting, try again\n".to_string();
            Err((app.name().to_string(), refused_by(text(StatusCode::SERVICE_UNAVAILABLE, body), Refusal::Stopping)))
        }
        Ensured::Paused => {
            rl.note = "node paused".into();
            let mut resp = text(StatusCode::SERVICE_UNAVAILABLE, "this server is paused, try another one\n".to_string());
            resp.headers_mut().insert(hyper::header::RETRY_AFTER, hyper::header::HeaderValue::from_static("5"));
            Err((app.name().to_string(), refused_by(resp, Refusal::Paused)))
        }
        Ensured::Crashing(left, why) => {
            let mut resp = failed(node, app.name(), "keeps crashing, try again later", &why, rl);
            *resp.status_mut() = StatusCode::SERVICE_UNAVAILABLE;
            resp.headers_mut().insert(hyper::header::RETRY_AFTER, (left.as_secs_f64().ceil() as u64).max(1).into());
            Err((app.name().to_string(), refused_by(resp, Refusal::Failed)))
        }
        Ensured::Failed(e) => {
            let resp = failed(node, app.name(), "failed to start", &e.to_string(), rl);
            Err((app.name().to_string(), refused_by(resp, Refusal::Failed)))
        }
    }
}

/// Refuses the request when the copy it entered, the least busy one, already
/// works on `max_in_flight` requests: a flood gets a quick 503 instead of a
/// queue that slows every request down. Open WebSockets don't count.
fn shed(node: &Node, app: &Arc<App>, i: Arc<Instance>, cold: bool, before: usize, rl: &mut ReqLog) -> Result<(Arc<Instance>, bool, usize), Fail> {
    let limit = i.spec.max_in_flight.unwrap_or(node.cfg.max_in_flight);
    let busy = i.requests_of(before);
    if busy < limit {
        return Ok((i, cold, before));
    }
    app.leave(&i);
    app.counters.shed.fetch_add(1, Ordering::Relaxed);
    rl.note = format!("busy: {busy} requests in flight in each copy (max_in_flight {limit})");
    let mut resp = text(StatusCode::SERVICE_UNAVAILABLE, format!("app '{}' is busy, try again\n", app.name()));
    resp.headers_mut().insert(hyper::header::RETRY_AFTER, hyper::header::HeaderValue::from_static("1"));
    Err((app.name().to_string(), refused_by(resp, Refusal::Full)))
}

/// At most one request per app is measured in this many ms (100 a second):
/// enough for the console's numbers, and free under heavy traffic.
const MEASURE_EVERY_MS: u64 = 10;

/// Measures only requests that start alone: overlapping ones share the
/// process's CPU and memory, so a per-request number would be wrong.
fn measure(rl: &mut ReqLog, app: &Arc<App>, instance: &Instance, before: usize) {
    rl.proc = None;
    if !rl.measures() {
        return;
    }
    let seq = app.counters.started_reqs.fetch_add(1, Ordering::SeqCst) + 1;
    let (now, last) = (crate::apps::app::now_ms(), app.counters.measured_at.load(Ordering::Relaxed));
    let due = now.saturating_sub(last) >= MEASURE_EVERY_MS
        && app.counters.measured_at.compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed).is_ok();
    if before == 0 && due {
        if let Some(b) = sample(instance.pid) {
            rl.proc = Some(Measured { app: app.clone(), pid: instance.pid, before: b, seq });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_time_limit_starts_when_the_upload_ends() {
        let ms = Duration::from_millis;
        let slow = |t| async move { tokio::time::sleep(ms(t)).await };
        // No body: from the start
        assert!(in_time(slow(10), Instant::now(), ms(500), None).await.is_some());
        assert!(in_time(slow(5000), Instant::now(), ms(50), None).await.is_none());

        // A body that keeps coming for longer than the limit, then an answer
        let at = Arc::new(AtomicU64::new(now_ms()));
        let sent = at.clone();
        let upload = async move {
            for _ in 0..12 {
                tokio::time::sleep(ms(50)).await;
                sent.store(now_ms(), Ordering::Relaxed);
            }
        };
        assert!(in_time(upload, Instant::now(), ms(400), Some(&at)).await.is_some());
        // One that stands still
        let t0 = Instant::now();
        assert!(in_time(slow(5000), t0, ms(100), Some(&at)).await.is_none());
        assert!(t0.elapsed() < ms(2000));
    }
}
