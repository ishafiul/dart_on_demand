//! Sends a request to an app instance.

use std::sync::Arc;

use hyper::body::Incoming;
use hyper::{Request, Response};

use super::body::Upload;
use super::conn::ConnCtx;
use crate::apps::Instance;
use crate::upstream::Conn;

/// How long a request waits for a busy app to accept its connection, before
/// it fails with 502.
const CONNECT_WAIT: std::time::Duration = std::time::Duration::from_millis(500);

pub enum FwdErr {
    /// No connection; the request was not sent and is handed back.
    Connect(String, Box<Request<Upload>>),
    Other(String),
}

/// Uses the client connection's kept connection, else a spare one, else a new
/// one. A connection the app already closed hands the request back, and the
/// next one is tried.
pub async fn forward(
    ctx: &ConnCtx,
    instance: &Arc<Instance>,
    mut req: Request<Upload>,
) -> Result<(Response<Incoming>, Conn), FwdErr> {
    let pool = &instance.pool;
    let mut sticky = ctx.take_sticky(instance);
    while let Some(mut c) = sticky.take().or_else(|| pool.take()) {
        if c.s.ready().await.is_err() {
            continue;
        }
        match c.s.try_send_request(req).await {
            Ok(resp) => return Ok((resp, c)),
            Err(mut e) => match e.take_message() {
                Some(r) => req = r, // not sent: try another connection
                None => return Err(FwdErr::Other(format!("send: {}", e.into_error()))),
            },
        }
    }
    let mut c = match pool.connect_waiting(CONNECT_WAIT).await {
        Ok(c) => c,
        Err(e) => return Err(FwdErr::Connect(e, Box::new(req))),
    };
    match c.s.try_send_request(req).await {
        Ok(resp) => Ok((resp, c)),
        Err(e) => Err(FwdErr::Other(format!("send: {}", e.into_error()))),
    }
}
