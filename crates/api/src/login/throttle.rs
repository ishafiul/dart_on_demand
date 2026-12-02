//! Limits on password sign-ins, so passwords can't be guessed at speed and a
//! flood of sign-ins can't use up the CPU (each check runs Argon2):
//!
//! - per account: `PER_ACCOUNT` failures in `WINDOW`, then that account's
//!   sign-ins are refused until the window ends;
//! - per client address: `PER_CLIENT` failures in `WINDOW` (password spraying
//!   across many accounts);
//! - at most `cores / 2` (at least 2) password checks at once; a sign-in that
//!   can't get a turn within `WAIT_TURN` is refused.
//!
//! Refused sign-ins never run Argon2. A success clears its account's count.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::{ConnectInfo, FromRequestParts};
use axum::http::request::Parts;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

pub const WINDOW: Duration = Duration::from_secs(15 * 60);
pub const PER_ACCOUNT: u32 = 10;
pub const PER_CLIENT: u32 = 30;
const WAIT_TURN: Duration = Duration::from_secs(5);
/// Forget counts once there are this many (an attacker can't grow it forever).
const MAX_KEYS: usize = 100_000;

struct Count {
    failures: u32,
    since: Instant,
}

pub struct Throttle {
    counts: Mutex<HashMap<String, Count>>,
    checks: Arc<Semaphore>,
}

impl Default for Throttle {
    fn default() -> Self {
        let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2);
        Throttle { counts: Mutex::default(), checks: Arc::new(Semaphore::new((cores / 2).max(2))) }
    }
}

fn keys(email: &str, client: Option<IpAddr>) -> [(Option<String>, u32); 2] {
    [(Some(format!("account:{email}")), PER_ACCOUNT), (client.map(|ip| format!("client:{ip}")), PER_CLIENT)]
}

impl Throttle {
    /// Err(seconds until it's allowed again) if `email` or `client` failed
    /// too often lately.
    pub fn check(&self, email: &str, client: Option<IpAddr>) -> Result<(), u64> {
        let counts = self.counts.lock().unwrap();
        for (key, limit) in keys(email, client) {
            let Some(c) = key.and_then(|k| counts.get(&k)) else { continue };
            let age = c.since.elapsed();
            if age < WINDOW && c.failures >= limit {
                return Err((WINDOW - age).as_secs().max(1));
            }
        }
        Ok(())
    }

    /// A turn to check a password, or None if none came within `WAIT_TURN`.
    pub async fn turn(&self) -> Option<OwnedSemaphorePermit> {
        tokio::time::timeout(WAIT_TURN, self.checks.clone().acquire_owned()).await.ok()?.ok()
    }

    pub fn failed(&self, email: &str, client: Option<IpAddr>) {
        let mut counts = self.counts.lock().unwrap();
        if counts.len() >= MAX_KEYS {
            counts.retain(|_, c| c.since.elapsed() < WINDOW);
            if counts.len() >= MAX_KEYS {
                counts.clear();
            }
        }
        for key in keys(email, client).into_iter().filter_map(|(k, _)| k) {
            let c = counts.entry(key).or_insert(Count { failures: 0, since: Instant::now() });
            if c.since.elapsed() >= WINDOW {
                *c = Count { failures: 0, since: Instant::now() };
            }
            c.failures += 1;
        }
    }

    pub fn succeeded(&self, email: &str) {
        self.counts.lock().unwrap().remove(&format!("account:{email}"));
    }
}

/// The client's address: the connection's peer, or, when that's a proxy on
/// this machine (Caddy, nginx, cloudflared), the address it added last to
/// `X-Forwarded-For`. None when unknown (tests, no connect info).
pub struct ClientIp(pub Option<IpAddr>);

impl<S: Send + Sync> FromRequestParts<S> for ClientIp {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        let peer = parts.extensions.get::<ConnectInfo<SocketAddr>>().map(|c| c.0.ip());
        let forwarded = || {
            let v = parts.headers.get("x-forwarded-for")?.to_str().ok()?;
            v.rsplit(',').next()?.trim().parse::<IpAddr>().ok()
        };
        Ok(ClientIp(match peer {
            Some(p) if p.is_loopback() => forwarded().or(Some(p)),
            p => p,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locks_an_account_then_a_client() {
        let t = Throttle::default();
        let ip: Option<IpAddr> = Some("203.0.113.9".parse().unwrap());
        for _ in 0..PER_ACCOUNT {
            assert!(t.check("a@x", ip).is_ok());
            t.failed("a@x", ip);
        }
        assert!(t.check("a@x", None).is_err(), "the account is locked from anywhere");
        assert!(t.check("b@x", None).is_ok());
        // Spraying other accounts from the same address.
        for i in 0..(PER_CLIENT - PER_ACCOUNT) {
            t.failed(&format!("u{i}@x"), ip);
        }
        assert!(t.check("c@x", ip).is_err(), "the client is locked");
        assert!(t.check("c@x", Some("198.51.100.1".parse().unwrap())).is_ok());
        t.succeeded("a@x");
        assert!(t.check("a@x", None).is_ok());
    }
}
