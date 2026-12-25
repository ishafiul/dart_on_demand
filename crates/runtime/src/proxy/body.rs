//! The response body sent to the client.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use bytes::Bytes;
use http_body_util::{Either, Full};
use hyper::body::{Body, Frame, Incoming};
use hyper::{Response, StatusCode};

use super::conn::ConnCtx;
use super::reqlog::ReqLog;
use crate::apps::{App, Instance};
use crate::upstream::Conn;

/// A response made by the node (errors, static files), the app's own body, or
/// one the node made for an app with a `bandwidth`.
pub type RespBody = Either<Full<Bytes>, Either<AppBody, Paced>>;

/// Holds a body back so its app keeps within its `bandwidth`.
#[derive(Default)]
pub struct Hold {
    /// Bytes a second; None: no limit.
    pub rate: Option<u64>,
    wait: Option<Pin<Box<tokio::time::Sleep>>>,
}

impl Hold {
    pub fn new(rate: Option<u64>) -> Hold {
        Hold { rate, wait: None }
    }

    /// Ready when more may be sent.
    fn poll(&mut self, cx: &mut Context<'_>) -> Poll<()> {
        if let Some(w) = &mut self.wait {
            std::task::ready!(w.as_mut().poll(cx));
            self.wait = None;
        }
        Poll::Ready(())
    }

    fn sent(&mut self, app: &App, bytes: usize) {
        let Some(rate) = self.rate else { return };
        let wait = app.pace.sent(bytes, rate, crate::apps::app::now_ns());
        if !wait.is_zero() {
            self.wait = Some(Box::pin(tokio::time::sleep(wait)));
        }
    }
}

/// Bytes the node has in memory, sent in pieces at the app's pace.
pub struct Paced {
    pub bytes: Bytes,
    pub app: Arc<App>,
    pub hold: Hold,
}

impl Body for Paced {
    type Data = Bytes;
    type Error = std::convert::Infallible;

    fn poll_frame(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
        if self.bytes.is_empty() {
            return Poll::Ready(None);
        }
        std::task::ready!(self.hold.poll(cx));
        let n = self.bytes.len().min(16 << 10);
        let piece = self.bytes.split_to(n);
        let Paced { app, hold, .. } = &mut *self;
        hold.sent(app, n);
        Poll::Ready(Some(Ok(Frame::data(piece))))
    }

    fn is_end_stream(&self) -> bool {
        self.bytes.is_empty()
    }

    fn size_hint(&self) -> hyper::body::SizeHint {
        hyper::body::SizeHint::with_exact(self.bytes.len() as u64)
    }
}

pub fn text(status: StatusCode, msg: impl Into<String>) -> Response<Full<Bytes>> {
    Response::builder()
        .status(status)
        .header("content-type", "text/plain; charset=utf-8")
        .body(Full::new(Bytes::from(msg.into())))
        .unwrap()
}

/// Counts a request as in flight in one process of the app until its response
/// body is fully sent (or dropped).
pub struct InFlight(pub Arc<App>, pub Arc<Instance>);

impl Drop for InFlight {
    fn drop(&mut self) {
        self.0.leave(&self.1);
    }
}

/// The app's response body, streamed through. When it ends (or the client
/// goes away) it keeps the app connection for the next request on this client
/// connection, writes the request's log line, and marks the request done.
pub struct AppBody {
    pub inner: Incoming,
    pub ended: bool,
    pub conn: Option<(Conn, Arc<Instance>)>,
    pub ctx: Arc<ConnCtx>,
    pub log: ReqLog,
    pub in_flight: InFlight,
    pub hold: Hold,
}

impl Body for AppBody {
    type Data = Bytes;
    type Error = hyper::Error;

    fn poll_frame(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Result<Frame<Bytes>, hyper::Error>>> {
        std::task::ready!(self.hold.poll(cx));
        let r = Pin::new(&mut self.inner).poll_frame(cx);
        match &r {
            Poll::Ready(None) => self.ended = true,
            Poll::Ready(Some(Ok(f))) => {
                if let Some(d) = f.data_ref() {
                    let AppBody { log, hold, in_flight, .. } = &mut *self;
                    log.response_bytes += d.len() as u64;
                    hold.sent(&in_flight.0, d.len());
                }
            }
            _ => {}
        }
        r
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> hyper::body::SizeHint {
        self.inner.size_hint()
    }
}

impl Drop for AppBody {
    fn drop(&mut self) {
        // Reuse the connection only if the app's response was read completely;
        // otherwise it may still carry the rest of this body.
        if let Some((c, i)) = self.conn.take() {
            if self.ended || self.inner.is_end_stream() {
                self.ctx.keep(i, c);
            }
        }
        // Log (and measure) before `in_flight` marks the request done.
        self.log.write(self.in_flight.0.name());
    }
}
