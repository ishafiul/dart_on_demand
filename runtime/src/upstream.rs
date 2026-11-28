//! Kept-alive HTTP/1 connections from the node to one app process.
//!
//! A connection is reused only after its response body was read to the end.
//! Most reuse doesn't touch the [`Pool`]: each client connection keeps its last
//! app connection (see `proxy::conn`), and only spares come back here.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use hyper::body::Incoming;
use hyper_util::rt::TokioIo;
use tokio::net::UnixStream;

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

pub struct Pool {
    pub socket: PathBuf,
    max_idle: usize,
    idle: Mutex<Vec<(Conn, Instant)>>,
    open: Arc<AtomicUsize>,
}

impl Pool {
    pub fn new(socket: PathBuf, max_idle: usize) -> Pool {
        Pool { socket, max_idle, idle: Mutex::new(Vec::new()), open: Arc::new(AtomicUsize::new(0)) }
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
        let stream = UnixStream::connect(&self.socket).await.map_err(|e| format!("connect: {e}"))?;
        let (s, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .map_err(|e| format!("handshake: {e}"))?;
        tokio::spawn(async move {
            let _ = conn.await;
        });
        self.open.fetch_add(1, Ordering::Relaxed);
        Ok(Conn { s, open: self.open.clone() })
    }
}
