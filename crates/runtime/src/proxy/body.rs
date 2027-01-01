//! The response body sent to the client.

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};

use bytes::Bytes;
use http_body_util::{BodyExt, Either, Full};
use hyper::body::{Body, Frame, Incoming};
use hyper::{Response, StatusCode};
use tokio::io::{AsyncRead, AsyncReadExt};

use super::conn::ConnCtx;
use super::reqlog::ReqLog;
use crate::platform::link;
use crate::router::Relay;
use crate::apps::app::now_ms;
use crate::apps::{App, Instance};
use crate::upstream::Conn;

/// A response made by the node (errors, small static files), the app's own
/// body, or one of the node's that is counted or paced as it goes out.
/// Or one that another node answers with.
pub type RespBody = Either<Own, Either<AppBody, Either<Served, Relay>>>;

/// The request's body on its way to the app.
pub struct Upload {
    inner: Either<Incoming, link::Body>,
    /// When the last part of it went on to the app (`now_ms`).
    at: Option<Arc<AtomicU64>>,
}

impl Upload {
    /// The body, and when its last part went on; None if there is no body.
    pub fn new(inner: Incoming) -> (Upload, Option<Arc<AtomicU64>>) {
        let at = (!inner.is_end_stream()).then(|| Arc::new(AtomicU64::new(now_ms())));
        (Upload { inner: Either::Left(inner), at: at.clone() }, at)
    }

    /// One that another node didn't take.
    pub fn from_link(b: link::Body) -> Upload {
        Upload { inner: Either::Right(b), at: None }
    }

    /// For another node.
    pub fn into_link(self) -> link::Body {
        self.boxed_unsync()
    }
}

impl Body for Upload {
    type Data = Bytes;
    type Error = link::BodyError;

    fn poll_frame(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Result<Frame<Bytes>, link::BodyError>>> {
        let r = Pin::new(&mut self.inner).poll_frame(cx);
        if let (Poll::Ready(_), Some(at)) = (&r, &self.at) {
            at.store(now_ms(), Ordering::Relaxed);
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

/// How much of a file is read at a time.
const PIECE: usize = 64 << 10;

/// A body the node makes itself.
pub enum Own {
    Bytes(Full<Bytes>),
    File(FileBody),
}

/// Part of a file, read as it is sent.
pub struct FileBody {
    file: tokio::fs::File,
    left: u64,
    buf: Vec<u8>,
}

impl Own {
    pub fn empty() -> Own {
        Own::from(Bytes::new())
    }

    /// `len` bytes of `file` from where it stands: in memory when there are
    /// few, else read as they are sent.
    pub async fn file(mut file: tokio::fs::File, len: u64) -> std::io::Result<Own> {
        if len > PIECE as u64 {
            file.set_max_buf_size(PIECE);
            return Ok(Own::File(FileBody { file, left: len, buf: Vec::new() }));
        }
        let mut all = vec![0; len as usize];
        file.read_exact(&mut all).await?;
        Ok(Own::from(Bytes::from(all)))
    }
}

impl From<Bytes> for Own {
    fn from(b: Bytes) -> Own {
        Own::Bytes(Full::new(b))
    }
}

impl From<Full<Bytes>> for Own {
    fn from(b: Full<Bytes>) -> Own {
        Own::Bytes(b)
    }
}

impl Body for Own {
    type Data = Bytes;
    type Error = std::io::Error;

    fn poll_frame(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
        let f = match self.get_mut() {
            Own::Bytes(b) => return Pin::new(b).poll_frame(cx).map_err(|e| match e {}),
            Own::File(f) => f,
        };
        if f.left == 0 {
            return Poll::Ready(None);
        }
        let most = f.left.min(PIECE as u64) as usize;
        f.buf.resize(most, 0);
        let mut into = tokio::io::ReadBuf::new(&mut f.buf);
        std::task::ready!(Pin::new(&mut f.file).poll_read(cx, &mut into))?;
        let n = into.filled().len();
        if n == 0 {
            // The answer promised more: end it broken, not short.
            return Poll::Ready(Some(Err(std::io::ErrorKind::UnexpectedEof.into())));
        }
        f.left -= n as u64;
        let mut piece = std::mem::take(&mut f.buf);
        piece.truncate(n);
        Poll::Ready(Some(Ok(Frame::data(piece.into()))))
    }

    fn is_end_stream(&self) -> bool {
        match self {
            Own::Bytes(b) => b.is_end_stream(),
            Own::File(f) => f.left == 0,
        }
    }

    fn size_hint(&self) -> hyper::body::SizeHint {
        match self {
            Own::Bytes(b) => b.size_hint(),
            Own::File(f) => hyper::body::SizeHint::with_exact(f.left),
        }
    }
}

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
    pub(crate) fn poll(&mut self, cx: &mut Context<'_>) -> Poll<()> {
        if let Some(w) = &mut self.wait {
            std::task::ready!(w.as_mut().poll(cx));
            self.wait = None;
        }
        Poll::Ready(())
    }

    pub(crate) fn sent(&mut self, app: &App, bytes: usize) {
        let Some(rate) = self.rate else { return };
        let wait = app.pace.sent(bytes, rate, crate::apps::app::now_ns());
        if !wait.is_zero() {
            self.wait = Some(Box::pin(tokio::time::sleep(wait)));
        }
    }
}

/// A body of the node's own whose bytes are counted as they go out, at the
/// app's pace. It writes the request's log line when it ends, or when the
/// client goes away.
pub struct Served {
    pub inner: Own,
    /// Read, not sent yet.
    pub piece: Bytes,
    pub app: Arc<App>,
    pub hold: Hold,
    pub log: ReqLog,
}

impl Body for Served {
    type Data = Bytes;
    type Error = std::io::Error;

    fn poll_frame(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
        let Served { inner, piece, app, hold, log } = &mut *self;
        std::task::ready!(hold.poll(cx));
        while piece.is_empty() {
            match std::task::ready!(Pin::new(&mut *inner).poll_frame(cx)) {
                Some(Ok(f)) => *piece = f.into_data().unwrap_or_default(),
                end => return Poll::Ready(end),
            }
        }
        let n = match hold.rate {
            Some(_) => piece.len().min(16 << 10),
            None => piece.len(),
        };
        log.response_bytes += n as u64;
        hold.sent(app, n);
        Poll::Ready(Some(Ok(Frame::data(piece.split_to(n)))))
    }

    fn is_end_stream(&self) -> bool {
        self.piece.is_empty() && self.inner.is_end_stream()
    }

    fn size_hint(&self) -> hyper::body::SizeHint {
        let left = self.inner.size_hint().exact().unwrap_or(0);
        hyper::body::SizeHint::with_exact(left + self.piece.len() as u64)
    }
}

impl Drop for Served {
    fn drop(&mut self) {
        self.log.write(self.app.name());
    }
}

pub fn text(status: StatusCode, msg: impl Into<String>) -> Response<Own> {
    Response::builder()
        .status(status)
        .header("content-type", "text/plain; charset=utf-8")
        .body(Own::from(Bytes::from(msg.into())))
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
    pub(crate) _there: Option<crate::router::There>,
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
