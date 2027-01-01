//! Sends a visitor's request to another node, and its answer back.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use bytes::Bytes;
use http_body_util::{BodyExt, Limited};
use hyper::body::{Body, Frame, Incoming};
use hyper::header::{HeaderValue, CONNECTION, CONTENT_LENGTH};
use hyper::{Request, Response};

use super::{Id, Refusal, There, APP, CLIENT, REFUSED, TICKET};
use crate::node::Node;
use crate::platform::kv::peer::FRONT;
use crate::platform::link::{self, whole, Kept};
use crate::proxy::body::{Hold, Own, Upload};

/// A body of at most this many bytes is kept until a node took the request,
/// so another one can get it. For a larger one, a place is kept first.
const KEEP_BODY: u64 = 64 << 10;
/// Most of an answer that says why a request wasn't taken.
const REFUSAL: usize = 64 << 10;
/// How long a node may take to keep a place: the app may have to start.
const PLACE_WITHIN: Duration = Duration::from_secs(120);

/// What came of it.
pub(crate) enum Passed {
    /// The app's answer, or the node's for it. Its body still comes.
    Answer(Response<Incoming>, Kept),
    /// No app saw the request, and here it is again. With the node's answer,
    /// if it gave one.
    Not(Option<(Refusal, Response<Own>)>, Box<Request<Upload>>),
    /// It may have reached the app. Why there's no answer.
    Broken(String),
    /// The visitor's request stopped coming.
    Unread(String),
}

fn head(req: &Request<Upload>, app: &str, client: Option<std::net::IpAddr>) -> Request<()> {
    let mut out = Request::new(());
    *out.method_mut() = req.method().clone();
    *out.uri_mut() = req.uri().clone();
    *out.headers_mut() = req.headers().clone();
    let h = out.headers_mut();
    if !crate::proxy::is_websocket(req) {
        // Between the visitor and this node only.
        h.remove(CONNECTION);
        h.remove("keep-alive");
    }
    h.insert(FRONT, HeaderValue::from_static("app"));
    h.insert(APP, HeaderValue::from_str(app).expect("a valid name"));
    if let Some(v) = client.and_then(|ip| HeaderValue::from_str(&ip.to_string()).ok()) {
        h.insert(CLIENT, v);
    }
    out
}

/// Sends `req` to the node `id`. `within`: how long its body may stand still.
pub(crate) async fn pass(node: &Arc<Node>, id: &Id, app: &str, client: Option<std::net::IpAddr>, req: Request<Upload>, within: Duration) -> Passed {
    let gone = node.router.gone(id);
    tokio::select! {
        p = send(node, id, app, client, req, within) => p,
        _ = gone => Passed::Broken("its machine doesn't answer any more".into()),
    }
}

async fn send(node: &Arc<Node>, id: &Id, app: &str, client: Option<std::net::IpAddr>, req: Request<Upload>, within: Duration) -> Passed {
    let link = node.supervisor.platform.kv.link();
    let mut out = head(&req, app, client);
    let (mut parts, body) = req.into_parts();
    let size = body.size_hint().upper();
    let small = size.is_some_and(|n| n <= KEEP_BODY);
    let (body, again) = if small {
        // Whole first: nothing is lost if this node doesn't take it.
        let bytes = match tokio::time::timeout(within, body.collect()).await {
            Ok(Ok(b)) => b.to_bytes(),
            Ok(Err(e)) => return Passed::Unread(e.to_string()),
            Err(_) => return Passed::Unread("its body didn't come in time".into()),
        };
        if !bytes.is_empty() {
            out.headers_mut().remove(hyper::header::TRANSFER_ENCODING);
            out.headers_mut().insert(CONTENT_LENGTH, bytes.len().into());
            parts.headers = {
                let mut h = parts.headers;
                h.remove(hyper::header::TRANSFER_ENCODING);
                h.insert(CONTENT_LENGTH, bytes.len().into());
                h
            };
        }
        (whole(bytes.clone()), Some(bytes))
    } else {
        let mut ask = Request::post("/").header(FRONT, "place").header(APP, app).body(whole(Bytes::new())).expect("a valid name");
        if let Some(c) = out.headers().get(CLIENT) {
            ask.headers_mut().insert(CLIENT, c.clone());
        }
        let back = |body| Box::new(Request::from_parts(parts.clone(), body));
        // No app sees this one, so any failure means another node may.
        let place = match tokio::time::timeout(PLACE_WITHIN, link.pass(id, ask)).await {
            Ok(Ok((resp, kept))) => match refusal(&resp) {
                Some(why) => return Passed::Not(Some((why, answer(resp, Some(kept)).await)), back(body)),
                None => {
                    let t = resp.headers().get(TICKET).cloned();
                    answer(resp, Some(kept)).await;
                    t
                }
            },
            Ok(Err(_)) | Err(_) => None,
        };
        let Some(ticket) = place else {
            node.router.choice.lock().unwrap().unreached(id);
            return Passed::Not(None, back(body));
        };
        out.headers_mut().insert(TICKET, ticket);
        (body.into_link(), None)
    };
    match link.pass(id, out.map(|()| body)).await {
        Ok((resp, kept)) => match refusal(&resp) {
            None => Passed::Answer(resp, kept),
            Some(why) => {
                let resp = answer(resp, Some(kept)).await;
                match again {
                    Some(b) => Passed::Not(Some((why, resp)), Box::new(Request::from_parts(parts, Upload::from_link(whole(b))))),
                    // It had a place for it, and lost it. The body is gone.
                    None => Passed::Broken("its machine stopped taking requests while this one came in".into()),
                }
            }
        },
        Err(f) => {
            node.router.choice.lock().unwrap().unreached(id);
            match f.unsent {
                Some(r) => Passed::Not(None, Box::new(Request::from_parts(parts, Upload::from_link(r.into_body())))),
                None => Passed::Broken(format!("the connection to its machine broke: {}", f.why)),
            }
        }
    }
}

fn refusal<B>(r: &Response<B>) -> Option<Refusal> {
    Refusal::from_name(r.headers().get(REFUSED)?.to_str().ok()?)
}

/// A node's short answer, read to its end.
async fn answer(resp: Response<Incoming>, kept: Option<Kept>) -> Response<Own> {
    let (mut head, body) = resp.into_parts();
    let bytes = Limited::new(body, REFUSAL).collect().await.map(|b| b.to_bytes());
    if let (Some(k), Ok(_)) = (kept, &bytes) {
        k.give_back();
    }
    head.headers.remove(REFUSED);
    Response::from_parts(head, Own::from(bytes.unwrap_or_default()))
}

/// Starts `app` on the node `id`, so it's ready when requests come.
pub(super) async fn start(node: &Arc<Node>, app: &str, id: &Id) {
    if super::is_here(node, id) {
        if let Some(a) = node.apps.get(app) {
            if let crate::apps::supervisor::Ensured::Ready { instance, .. } = node.supervisor.ensure_running(&a, &node.apps).await {
                a.leave(&instance);
            }
        }
        return;
    }
    let ask = Request::post("/").header(FRONT, "start").header(APP, app).body(whole(Bytes::new())).expect("a valid name");
    match tokio::time::timeout(PLACE_WITHIN, node.supervisor.platform.kv.link().pass(id, ask)).await {
        Ok(Ok((resp, kept))) => {
            let why = refusal(&resp);
            answer(resp, Some(kept)).await;
            if let Some(why) = why {
                super::refused(node, app, id, why);
            }
        }
        _ => node.router.choice.lock().unwrap().unreached(id),
    }
}

/// An answer on its way from another node to the visitor.
pub struct Relay {
    inner: Incoming,
    kept: Option<Kept>,
    gone: Pin<Box<dyn Future<Output = ()> + Send>>,
    /// Counted there until the whole answer came.
    _there: There,
    pub app: Arc<crate::apps::App>,
    pub hold: Hold,
    ended: bool,
}

impl Relay {
    pub(crate) fn new(node: &Node, there: There, app: Arc<crate::apps::App>, inner: Incoming, kept: Kept, hold: Hold) -> Relay {
        let gone = Box::pin(node.router.gone(&there.id));
        Relay { inner, kept: Some(kept), gone, _there: there, app, hold, ended: false }
    }
}

impl Body for Relay {
    type Data = Bytes;
    type Error = link::BodyError;

    fn poll_frame(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
        let me = &mut *self;
        std::task::ready!(me.hold.poll(cx));
        match Pin::new(&mut me.inner).poll_frame(cx) {
            Poll::Ready(None) => {
                me.ended = true;
                Poll::Ready(None)
            }
            Poll::Ready(Some(Ok(f))) => {
                if let Some(d) = f.data_ref() {
                    me.hold.sent(&me.app, d.len());
                }
                Poll::Ready(Some(Ok(f)))
            }
            Poll::Ready(Some(Err(e))) => Poll::Ready(Some(Err(e.into()))),
            Poll::Pending => match me.gone.as_mut().poll(cx) {
                // Ends the visitor's answer broken, not short.
                Poll::Ready(()) => Poll::Ready(Some(Err("the machine that answers is gone".into()))),
                Poll::Pending => Poll::Pending,
            },
        }
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> hyper::body::SizeHint {
        self.inner.size_hint()
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        if let Some(k) = self.kept.take().filter(|_| self.ended || self.inner.is_end_stream()) {
            k.give_back();
        }
    }
}

/// Passes bytes both ways between a visitor's WebSocket and another node.
pub(crate) async fn tunnel(node: Arc<Node>, there: There, client: hyper::upgrade::OnUpgrade, other: hyper::upgrade::OnUpgrade) {
    let gone = node.router.gone(&there.id);
    drop(node);
    let pass = async {
        if let (Ok(c), Ok(o)) = (client.await, other.await) {
            let _ = tokio::io::copy_bidirectional(&mut hyper_util::rt::TokioIo::new(c), &mut hyper_util::rt::TokioIo::new(o)).await;
        }
    };
    tokio::select! {
        _ = pass => {}
        _ = gone => {}
    }
    drop(there);
}
