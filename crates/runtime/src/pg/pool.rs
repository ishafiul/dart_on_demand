//! One app's pool of connections to one database. Pools are never shared
//! between apps, even with the same URL: a session's leftovers can then reach
//! only another session of the same app.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use super::server::{ServerConn, Target};
use crate::telemetry::format::ms;
use crate::telemetry::log::{log, Event};

/// An idle connection unused for this long is checked before it's lent.
const CHECK_AFTER: Duration = Duration::from_secs(30);

pub struct Pool {
    pub binding: String,
    pub target: Target,
    /// Logged in and reset, newest last.
    idle: Mutex<Vec<ServerConn>>,
    /// One permit per connection in use: at most `max` lent at once, and a
    /// connection is only opened while holding one, so at most `max` exist.
    permits: Arc<Semaphore>,
    pub max: usize,
    open: AtomicUsize,
    /// How long an app waits for a free connection.
    wait: Duration,
    /// Idle connections close after this long.
    idle_timeout: Duration,
}

/// A connection lent to one session. Dropped without `give_back` (the app
/// went away mid-query, or the session was cancelled), it closes.
pub struct Lent {
    conn: Option<ServerConn>,
    pool: Arc<Pool>,
    _permit: OwnedSemaphorePermit,
}

impl Pool {
    pub fn new(binding: &str, target: Target, max: usize, wait: Duration, idle_timeout: Duration) -> Pool {
        Pool {
            binding: binding.to_string(),
            target,
            idle: Mutex::new(Vec::new()),
            permits: Arc::new(Semaphore::new(max)),
            max,
            open: AtomicUsize::new(0),
            wait,
            idle_timeout,
        }
    }

    /// A connection: an idle one if there is one (checked if it sat a while),
    /// else a new one. Waits up to `wait` when all `max` are in use.
    pub async fn get(self: &Arc<Self>) -> Result<Lent, String> {
        let permit = match tokio::time::timeout(self.wait, self.permits.clone().acquire_owned()).await {
            Ok(Ok(p)) => p,
            _ => {
                return Err(format!(
                    "all {} connections of the pool are in use (waited {:?}); raise max_connections or use fewer at once",
                    self.max, self.wait
                ))
            }
        };
        loop {
            let Some(mut c) = self.idle.lock().unwrap().pop() else { break };
            let idle = c.last_used.elapsed();
            if idle >= self.idle_timeout || (idle >= CHECK_AFTER && c.simple("").await.is_err()) {
                self.open.fetch_sub(1, Ordering::Relaxed);
                continue; // closed by dropping it
            }
            return Ok(Lent { conn: Some(c), pool: self.clone(), _permit: permit });
        }
        let t0 = Instant::now();
        let conn = self.target.connect().await.map_err(|e| {
            log(Event::Warn, &self.target.app, format!("postgres {}: {}: {e}", self.binding, self.target.url.describe()));
            e
        })?;
        let open = self.open.fetch_add(1, Ordering::Relaxed) + 1;
        log(
            Event::Info,
            &self.target.app,
            format!(
                "postgres {}: connected to {} in {} ({open} of {} open)",
                self.binding,
                self.target.url.describe(),
                ms(t0.elapsed()),
                self.max
            ),
        );
        Ok(Lent { conn: Some(conn), pool: self.clone(), _permit: permit })
    }

    /// Closes connections idle for `idle_timeout`.
    pub fn close_idle(&self) {
        let mut idle = self.idle.lock().unwrap();
        let before = idle.len();
        idle.retain(|c| c.last_used.elapsed() < self.idle_timeout);
        let closed = before - idle.len();
        if closed > 0 {
            self.open.fetch_sub(closed, Ordering::Relaxed);
        }
    }

    pub fn open(&self) -> usize {
        self.open.load(Ordering::Relaxed)
    }
}

impl Lent {
    pub fn conn(&mut self) -> &mut ServerConn {
        self.conn.as_mut().expect("lent connection")
    }

    /// Resets the connection (see `ServerConn::reset`) and puts it back; it
    /// closes instead if that fails.
    pub async fn give_back(mut self, status: u8) {
        if self.conn().reset(status).await.is_ok() {
            let conn = self.conn.take().unwrap();
            self.pool.idle.lock().unwrap().push(conn);
        }
    }
}

impl Drop for Lent {
    fn drop(&mut self) {
        if self.conn.take().is_some() {
            self.pool.open.fetch_sub(1, Ordering::Relaxed);
        }
    }
}
