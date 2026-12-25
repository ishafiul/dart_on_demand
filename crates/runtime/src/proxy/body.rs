//! The response body sent to the client.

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

/// Either a small response made by the node (errors) or the app's own body.
pub type RespBody = Either<Full<Bytes>, AppBody>;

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
}

impl Body for AppBody {
    type Data = Bytes;
    type Error = hyper::Error;

    fn poll_frame(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Result<Frame<Bytes>, hyper::Error>>> {
        let r = Pin::new(&mut self.inner).poll_frame(cx);
        match &r {
            Poll::Ready(None) => self.ended = true,
            Poll::Ready(Some(Ok(f))) => {
                if let Some(d) = f.data_ref() {
                    self.log.response_bytes += d.len() as u64;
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
