//! The public HTTP server.
//!
//! - [`resolve`]: which app a request is for (Host subdomain, `x-app`).
//! - [`handler`]: per request: find the app, enter it (fast path or via the
//!   supervisor), forward, and stream the response back.
//! - [`forward`]: sends a request to the app over a kept connection.
//! - [`conn`]: state kept per client connection (its app, its app connection).
//! - [`body`]: the response body wrapper that finishes a request when it ends.
//! - [`reqlog`]: one log line per request.
//! - `assets`: an app's static files, served without waking it.
//!
//! On several nodes, the main one may pass a request on to another: see
//! [`crate::router`].

mod assets;
pub mod body;
pub mod client;
pub mod conn;
pub mod forward;
pub mod handler;
mod ws;
pub mod reqlog;
pub mod resolve;

pub(crate) use ws::is_websocket;

use std::sync::Arc;
use std::time::Duration;

use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::{TokioIo, TokioTimer};
use tokio::net::TcpListener;

use crate::config::Config;
use crate::node::Node;

/// Binds the listen addresses. By default both loopbacks: `*.localhost`
/// resolves to ::1 first, and another process on [::1]:port would otherwise
/// silently answer those requests.
pub async fn bind(cfg: &Config) -> Result<Vec<TcpListener>, String> {
    let mut listeners = Vec::new();
    match &cfg.listen {
        Some(addr) => listeners.push(TcpListener::bind(addr).await.map_err(|e| format!("cannot listen on {addr}: {e}"))?),
        None => {
            for addr in [format!("127.0.0.1:{}", cfg.port), format!("[::1]:{}", cfg.port)] {
                listeners.push(TcpListener::bind(&addr).await.map_err(|e| {
                    format!(
                        "cannot listen on {addr}: {e}\n       another process uses port {}; pick another with RUNTIME_PORT=",
                        cfg.port
                    )
                })?);
            }
        }
    }
    Ok(listeners)
}

/// How long a request's headers may take, and a connection may wait for its
/// next request: a client that never finishes them would keep it for good.
/// Longer than proxies keep one they don't use (Caddy: 2 minutes), so none
/// sends a request on a connection that just closed.
const HEADERS_WITHIN: Duration = Duration::from_secs(130);

/// Accepts connections forever, one task per connection.
pub fn serve(node: Arc<Node>, listeners: Vec<TcpListener>) {
    for listener in listeners {
        let node = node.clone();
        tokio::spawn(async move {
            let mut errors = nodelog::AcceptErrors::default();
            loop {
                let (stream, peer) = match listener.accept().await {
                    Ok(c) => c,
                    Err(e) => {
                        tokio::time::sleep(errors.pause("the apps' port", &e)).await;
                        continue;
                    }
                };
                let _ = stream.set_nodelay(true);
                let node = node.clone();
                tokio::spawn(async move {
                    let ctx = Arc::new(conn::ConnCtx::from(Some(peer)));
                    let svc = service_fn(move |req| handler::handle(node.clone(), ctx.clone(), req));
                    let _ = http1::Builder::new()
                        .timer(TokioTimer::new())
                        .header_read_timeout(HEADERS_WITHIN)
                        .serve_connection(TokioIo::new(stream), svc)
                        .with_upgrades()
                        .await;
                });
            }
        });
    }
}
