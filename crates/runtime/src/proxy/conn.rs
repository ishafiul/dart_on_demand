//! State of one client connection. HTTP/1 serves its requests one at a time,
//! so these locks are never contended.

use std::sync::{Arc, Mutex};
use std::time::Instant;

use crate::apps::{App, Instance, Registry};
use crate::upstream::{self, Conn};

pub struct ConnCtx {
    /// The client's address, for live logs.
    pub peer: Option<std::net::SocketAddr>,
    /// The app the last request used, so the next one skips the registry.
    app: Mutex<Option<Arc<App>>>,
    /// The app connection the last request used, reused by the next one.
    sticky: Mutex<Option<(Arc<Instance>, Conn, Instant)>>,
}

impl Default for ConnCtx {
    fn default() -> Self {
        ConnCtx::new()
    }
}

impl ConnCtx {
    pub fn new() -> ConnCtx {
        ConnCtx::from(None)
    }

    /// A connection from `peer`.
    pub fn from(peer: Option<std::net::SocketAddr>) -> ConnCtx {
        ConnCtx { peer, app: Mutex::new(None), sticky: Mutex::new(None) }
    }

    /// The app for `name`: the last one if it matches, else from the registry.
    pub fn app(&self, registry: &Registry, name: &str) -> Option<Arc<App>> {
        let mut cached = self.app.lock().unwrap();
        if let Some(a) = cached.as_ref() {
            if a.name() == name && !a.is_removed() {
                return Some(a.clone());
            }
        }
        let a = registry.get(name)?;
        *cached = Some(a.clone());
        Some(a)
    }

    /// The kept connection, if it belongs to this instance and isn't too old.
    pub fn take_sticky(&self, instance: &Arc<Instance>) -> Option<Conn> {
        let (i, c, at) = self.sticky.lock().unwrap().take()?;
        if Arc::ptr_eq(&i, instance) && at.elapsed() < upstream::IDLE_MAX {
            Some(c)
        } else {
            i.pool.put_at(c, at);
            None
        }
    }

    /// Keeps a connection whose response was read completely.
    pub fn keep(&self, instance: Arc<Instance>, c: Conn) {
        let mut g = self.sticky.lock().unwrap();
        if g.is_none() {
            *g = Some((instance, c, Instant::now()));
        } else {
            drop(g);
            instance.pool.put(c);
        }
    }
}

impl Drop for ConnCtx {
    fn drop(&mut self) {
        // The client went away: its app connection becomes a spare.
        if let Some((i, c, at)) = self.sticky.get_mut().unwrap().take() {
            i.pool.put_at(c, at);
        }
    }
}
