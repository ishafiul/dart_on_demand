//! The deploy service's port. Like `axum::serve`, with a limit on how long a
//! request's headers may take: without one, a client that never finishes them
//! keeps its connection for good.

use std::convert::Infallible;
use std::future::Future;
use std::net::SocketAddr;
use std::time::Duration;

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::Router;
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::Request;
use hyper_util::rt::{TokioIo, TokioTimer};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, watch};
use tower::ServiceExt;

/// How long a request's headers may take, and a connection may wait for its
/// next request. Longer than proxies keep one they don't use (Caddy: 2
/// minutes), so none sends a request on a connection that just closed.
pub const HEADERS_WITHIN: Duration = Duration::from_secs(130);

/// Serves `app` until `stop`, then finishes the requests in progress.
pub async fn serve(listener: TcpListener, app: Router, headers_within: Duration, stop: impl Future<Output = ()>) {
    let (stopping, stopped) = watch::channel(());
    // Closed once every connection has dropped its end.
    let (open, mut all_closed) = mpsc::channel::<()>(1);
    let mut stop = std::pin::pin!(stop);
    loop {
        let accepted = tokio::select! {
            _ = &mut stop => break,
            a = listener.accept() => a,
        };
        let (stream, peer) = match accepted {
            Ok(c) => c,
            Err(e) => {
                // Such as out of file descriptors: not at full speed.
                tracing::warn!("accepting a connection: {e}");
                tokio::time::sleep(Duration::from_millis(500)).await;
                continue;
            }
        };
        let _ = stream.set_nodelay(true);
        let (app, mut stopped, open) = (app.clone(), stopped.clone(), open.clone());
        tokio::spawn(async move {
            let answer = service_fn(move |req: Request<Incoming>| {
                let mut req = req.map(Body::new);
                req.extensions_mut().insert(ConnectInfo::<SocketAddr>(peer));
                let app = app.clone();
                async move { Ok::<_, Infallible>(app.oneshot(req).await.unwrap_or_else(|never| match never {})) }
            });
            let conn = http1::Builder::new()
                .timer(TokioTimer::new())
                .header_read_timeout(headers_within)
                .serve_connection(TokioIo::new(stream), answer)
                .with_upgrades();
            let mut conn = std::pin::pin!(conn);
            tokio::select! {
                _ = conn.as_mut() => {}
                _ = stopped.changed() => {
                    conn.as_mut().graceful_shutdown();
                    let _ = conn.await;
                }
            }
            drop(open);
        });
    }
    drop(listener);
    drop(stopping);
    drop(open);
    all_closed.recv().await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::routing::get;
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpStream;
    use tokio::sync::Notify;

    async fn start(within: Duration) -> (SocketAddr, Arc<Notify>, tokio::task::JoinHandle<()>) {
        let slow = || async {
            tokio::time::sleep(Duration::from_millis(400)).await;
            "done"
        };
        let who = |ConnectInfo(a): ConnectInfo<SocketAddr>| async move { a.ip().to_string() };
        let app = Router::new().route("/slow", get(slow)).route("/who", get(who));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (at, stop) = (listener.local_addr().unwrap(), Arc::new(Notify::new()));
        let told = stop.clone();
        let served = tokio::spawn(async move { serve(listener, app, within, async move { told.notified().await }).await });
        (at, stop, served)
    }

    async fn rest(mut s: TcpStream) -> String {
        let mut out = String::new();
        tokio::time::timeout(Duration::from_secs(5), s.read_to_string(&mut out)).await.expect("still open").unwrap();
        out
    }

    #[tokio::test]
    async fn half_sent_headers_run_out_of_time() {
        // Given a client that never ends its headers
        let (at, _stop, _served) = start(Duration::from_millis(200)).await;
        let mut s = TcpStream::connect(at).await.unwrap();
        s.write_all(b"GET /who HTTP/1.1\r\nhost: x\r\n").await.unwrap();
        // Then its connection is closed, without an answer
        assert!(!rest(s).await.contains("200 OK"));
        // And one whose answer takes longer than that gets it
        let mut s = TcpStream::connect(at).await.unwrap();
        s.write_all(b"GET /slow HTTP/1.1\r\nhost: x\r\n\r\n").await.unwrap();
        assert!(rest(s).await.ends_with("done"));
    }

    #[tokio::test]
    async fn stopping_finishes_requests_and_closes_idle_connections() {
        let (at, stop, served) = start(Duration::from_secs(60)).await;
        let idle = TcpStream::connect(at).await.unwrap();
        let mut busy = TcpStream::connect(at).await.unwrap();
        busy.write_all(b"GET /slow HTTP/1.1\r\nhost: x\r\n\r\n").await.unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        stop.notify_one();
        assert!(rest(busy).await.ends_with("done"));
        assert_eq!(rest(idle).await, "");
        tokio::time::timeout(Duration::from_secs(5), served).await.expect("it stops").unwrap();
    }

    #[tokio::test]
    async fn handlers_see_the_clients_address() {
        let (at, _stop, _served) = start(Duration::from_secs(60)).await;
        let mut s = TcpStream::connect(at).await.unwrap();
        s.write_all(b"GET /who HTTP/1.1\r\nhost: x\r\nconnection: close\r\n\r\n").await.unwrap();
        assert!(rest(s).await.ends_with("127.0.0.1"));
    }
}
