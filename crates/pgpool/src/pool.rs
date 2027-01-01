//! One app's pool of connections to one database. Pools are never shared
//! between apps, even with the same URL: a session's leftovers can then reach
//! only another session of the same app.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use super::server::{ServerConn, Target};
use nodelog::format::ms;
use nodelog::log::{log, Event};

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
    max: Mutex<Max>,
    open: AtomicUsize,
    /// How long an app waits for a free connection.
    wait: Duration,
    /// Idle connections close after this long.
    idle_timeout: Duration,
}

struct Max {
    connections: usize,
    /// Permits to take back once their connections are: `max` was lowered
    /// while they were lent.
    owed: usize,
}

/// A connection lent to one session. Dropped without `give_back` (the app
/// went away mid-query, or the session was cancelled), it closes.
pub struct Lent {
    conn: Option<ServerConn>,
    pool: Arc<Pool>,
    permit: Option<OwnedSemaphorePermit>,
}

impl Pool {
    pub fn new(binding: &str, target: Target, max: usize, wait: Duration, idle_timeout: Duration) -> Pool {
        Pool {
            binding: binding.to_string(),
            target,
            idle: Mutex::new(Vec::new()),
            permits: Arc::new(Semaphore::new(max)),
            max: Mutex::new(Max { connections: max, owed: 0 }),
            open: AtomicUsize::new(0),
            wait,
            idle_timeout,
        }
    }

    pub fn max(&self) -> usize {
        self.max.lock().unwrap().connections
    }

    /// Changes how many connections may be open. With more than that in use,
    /// they close as their sessions end.
    pub fn set_max(&self, to: usize) {
        let mut m = self.max.lock().unwrap();
        let from = std::mem::replace(&mut m.connections, to);
        if to >= from {
            let kept = m.owed.min(to - from);
            m.owed -= kept;
            self.permits.add_permits(to - from - kept);
            return;
        }
        m.owed += from - to - self.permits.forget_permits(from - to);
        drop(m);
        let mut idle = self.idle.lock().unwrap();
        while self.open() > to && idle.pop().is_some() {
            self.open.fetch_sub(1, Ordering::Relaxed);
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
                    self.max(), self.wait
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
            return Ok(Lent { conn: Some(c), pool: self.clone(), permit: Some(permit) });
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
                self.max()
            ),
        );
        Ok(Lent { conn: Some(conn), pool: self.clone(), permit: Some(permit) })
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
        if self.pool.open() <= self.pool.max() && self.conn().reset(status).await.is_ok() {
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
        let mut m = self.pool.max.lock().unwrap();
        if m.owed > 0 {
            m.owed -= 1;
            self.permit.take().expect("held until now").forget();
        }
    }
}
