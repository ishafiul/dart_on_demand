//! Kept-alive HTTP/1 connections from the node to one app process.
//!
//! A connection is reused only after its response body was read to the end.
//! Most reuse doesn't touch the [`Pool`]: each client connection keeps its last
//! app connection (see `proxy::conn`), and only spares come back here.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use hyper::body::Incoming;
use hyper_util::rt::TokioIo;
use tokio::net::{TcpStream, UnixStream};

pub type Sender = hyper::client::conn::http1::SendRequest<Incoming>;

/// Drop idle connections before the app does (rust_http closes them after 30s).
pub const IDLE_MAX: Duration = Duration::from_secs(20);

/// One connection to an app process. Counted in its pool while open.
pub struct Conn {
    pub s: Sender,
    open: Arc<AtomicUsize>,
}

impl Drop for Conn {
    fn drop(&mut self) {
        self.open.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Where an app process serves HTTP.
#[derive(Clone, Debug)]
pub enum Target {
    /// Its private Unix socket (`APP_SOCKET`).
    Unix(PathBuf),
    /// A loopback TCP port (`PORT`), for apps with `listen = "port"`.
    Tcp(SocketAddr),
}

impl Target {
    /// A loopback port nobody uses right now, for an app to listen on.
    pub fn free_port() -> Result<Target, String> {
        let err = |e: std::io::Error| format!("find a free port: {e}");
        let l = std::net::TcpListener::bind("127.0.0.1:0").map_err(err)?;
        Ok(Target::Tcp(l.local_addr().map_err(err)?))
    }
}

pub struct Pool {
    pub target: Target,
    max_idle: usize,
    idle: Mutex<Vec<(Conn, Instant)>>,
    open: Arc<AtomicUsize>,
}

impl Pool {
    pub fn new(target: Target, max_idle: usize) -> Pool {
        Pool { target, max_idle, idle: Mutex::new(Vec::new()), open: Arc::new(AtomicUsize::new(0)) }
    }

    /// A spare connection, newest first.
    pub fn take(&self) -> Option<Conn> {
        let mut idle = self.idle.lock().unwrap();
        while let Some((c, at)) = idle.pop() {
            if !c.s.is_closed() && at.elapsed() < IDLE_MAX {
                return Some(c);
            }
        }
        None
    }

    pub fn put(&self, c: Conn) {
        self.put_at(c, Instant::now());
    }

    /// Returns a connection last used at `at` (dropped if too old or closed).
    pub fn put_at(&self, c: Conn, at: Instant) {
        if c.s.is_closed() || at.elapsed() >= IDLE_MAX {
            return;
        }
        let mut idle = self.idle.lock().unwrap();
        if idle.len() >= self.max_idle {
            idle.retain(|(c, at)| !c.s.is_closed() && at.elapsed() < IDLE_MAX);
            if idle.len() >= self.max_idle {
                return; // full: this connection closes when dropped
            }
        }
        idle.push((c, at));
    }

    /// Closes all spare connections.
    pub fn clear(&self) {
        self.idle.lock().unwrap().clear();
    }

    /// Open connections: in use, kept by client connections, and spare.
    pub fn open_count(&self) -> usize {
        self.open.load(Ordering::Relaxed)
    }

    pub async fn connect(&self) -> Result<Conn, String> {
        self.dial().await.map_err(|(_, e)| e)
    }

    /// Like `connect`, for a running app: waits out a full accept queue for
    /// up to `wait`. Under a burst of new connections an app's queue (at most
    /// 128 on macOS) refuses some, though it takes them a moment later.
    pub async fn connect_waiting(&self, wait: Duration) -> Result<Conn, String> {
        let deadline = Instant::now() + wait;
        let mut pause = Duration::from_millis(1);
        loop {
            match self.dial().await {
                Err((true, _)) if Instant::now() + pause < deadline => {
                    tokio::time::sleep(pause).await;
                    pause = (pause * 2).min(Duration::from_millis(20));
                }
                r => return r.map_err(|(_, e)| e),
            }
        }
    }

    /// A new connection, or why not and whether the app was only busy.
    async fn dial(&self) -> Result<Conn, (bool, String)> {
        let failed = |e: std::io::Error| {
            let busy = matches!(e.kind(), std::io::ErrorKind::ConnectionRefused | std::io::ErrorKind::WouldBlock);
            (busy, format!("connect: {e}"))
        };
        let s = match &self.target {
            Target::Unix(path) => handshake(UnixStream::connect(path).await.map_err(failed)?).await,
            Target::Tcp(addr) => {
                let stream = TcpStream::connect(addr).await.map_err(failed)?;
                let _ = stream.set_nodelay(true);
                handshake(stream).await
            }
        }
        .map_err(|e| (false, e))?;
        self.open.fetch_add(1, Ordering::Relaxed);
        Ok(Conn { s, open: self.open.clone() })
    }
}

async fn handshake<S>(stream: S) -> Result<Sender, String>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let (s, conn) =
        hyper::client::conn::http1::handshake(TokioIo::new(stream)).await.map_err(|e| format!("handshake: {e}"))?;
    tokio::spawn(async move {
        let _ = conn.await;
    });
    Ok(s)
}
