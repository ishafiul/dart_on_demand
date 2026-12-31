//! Limits on password sign-ins, so passwords can't be guessed at speed and a
//! flood of sign-ins can't use up the CPU (each check runs Argon2):
//!
//! - per account: `PER_ACCOUNT` failures in `WINDOW`, then that account's
//!   sign-ins are refused until the window ends;
//! - per client address (IPv6: per /64 network): `PER_CLIENT` failures in
//!   `WINDOW` (password spraying across many accounts);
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
/// Most counts kept (an attacker can't grow it forever).
const MAX_KEYS: usize = 100_000;
/// How often the counts that are over are forgotten.
const CLEAN_EVERY: Duration = Duration::from_secs(60);
/// Longest email there can be: a longer one is nobody's, and isn't counted.
pub const MAX_EMAIL: usize = 254;

struct Count {
    failures: u32,
    since: Instant,
    /// Reaching the limit was told to [`Throttle::reached`]'s caller.
    told: bool,
}

/// The failures lately, by [`keys`].
struct Counts {
    all: HashMap<String, Count>,
    cleaned: Instant,
}

impl Counts {
    /// Forgets the counts that are over and, to stay under `max`, those with
    /// the fewest failures, the oldest first: a lockout is the last to go.
    fn clean(&mut self, max: usize) {
        if self.cleaned.elapsed() >= CLEAN_EVERY || self.all.len() >= max {
            self.all.retain(|_, c| c.since.elapsed() < WINDOW);
            self.cleaned = Instant::now();
        }
        if self.all.len() < max {
            return;
        }
        let mut order: Vec<(u32, Instant, String)> = self.all.iter().map(|(k, c)| (c.failures, c.since, k.clone())).collect();
        order.sort();
        // Some room at once, so this isn't done for every sign-in.
        for (_, _, key) in order.into_iter().take((max / 10).max(1)) {
            self.all.remove(&key);
        }
    }
}

pub struct Throttle {
    counts: Mutex<Counts>,
    checks: Arc<Semaphore>,
}

impl Default for Throttle {
    fn default() -> Self {
        let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2);
        Throttle { counts: Mutex::new(Counts { all: HashMap::new(), cleaned: Instant::now() }), checks: Arc::new(Semaphore::new((cores / 2).max(2))) }
    }
}

/// The address a client is counted by: an IPv6 network of 64 bits is one
/// client, since it can use any address in it.
pub fn client_key(ip: IpAddr) -> IpAddr {
    match ip.to_canonical() {
        IpAddr::V6(v6) => IpAddr::V6((u128::from(v6) >> 64 << 64).into()),
        v4 => v4,
    }
}

fn keys(email: &str, client: Option<IpAddr>) -> Vec<(String, u32)> {
    let client = client.map(|ip| (format!("client:{}", client_key(ip)), PER_CLIENT));
    [Some((format!("account:{email}"), PER_ACCOUNT)), client].into_iter().flatten().collect()
}

impl Throttle {
    /// Counts a sign-in as failed before its password is checked, so many at
    /// once can't all pass. Err(seconds until it's allowed again), counting
    /// nothing, if `email` or `client` failed too often lately. Then call
    /// [`Throttle::succeeded`] or [`Throttle::unchecked`], or neither if the
    /// password was wrong.
    pub fn start(&self, email: &str, client: Option<IpAddr>) -> Result<(), u64> {
        let mut counts = self.counts.lock().unwrap();
        let keys = keys(email, client);
        for (key, limit) in &keys {
            let Some(c) = counts.all.get(key) else { continue };
            let age = c.since.elapsed();
            if age < WINDOW && c.failures >= *limit {
                return Err((WINDOW - age).as_secs().max(1));
            }
        }
        counts.clean(MAX_KEYS);
        for (key, _) in keys {
            let c = counts.all.entry(key).or_insert(Count { failures: 0, since: Instant::now(), told: false });
            if c.since.elapsed() >= WINDOW {
                *c = Count { failures: 0, since: Instant::now(), told: false };
            }
            c.failures += 1;
        }
        Ok(())
    }

    /// After a failure: whether the account, and the client, are now locked
    /// out. Says so once each time that happens, for the audit log.
    pub fn reached(&self, email: &str, client: Option<IpAddr>) -> (bool, bool) {
        let mut counts = self.counts.lock().unwrap();
        let mut hit = keys(email, client).into_iter().map(|(key, limit)| {
            let Some(c) = counts.all.get_mut(&key).filter(|c| c.failures >= limit && !c.told) else { return false };
            c.told = true;
            true
        });
        (hit.next().unwrap_or(false), hit.next().unwrap_or(false))
    }

    /// A turn to check a password, or None if none came within `WAIT_TURN`.
    pub async fn turn(&self) -> Option<OwnedSemaphorePermit> {
        tokio::time::timeout(WAIT_TURN, self.checks.clone().acquire_owned()).await.ok()?.ok()
    }

    /// The password was never checked: it doesn't count.
    pub fn unchecked(&self, email: &str, client: Option<IpAddr>) {
        let mut counts = self.counts.lock().unwrap();
        for (key, _) in keys(email, client) {
            if let Some(c) = counts.all.get_mut(&key) {
                c.failures = c.failures.saturating_sub(1);
            }
        }
    }

    /// The password was right: the account starts again from none.
    pub fn succeeded(&self, email: &str, client: Option<IpAddr>) {
        self.unchecked(email, client);
        self.counts.lock().unwrap().all.remove(&format!("account:{email}"));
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
            assert!(t.start("a@x", ip).is_ok());
        }
        assert_eq!(t.reached("a@x", ip), (true, false));
        assert_eq!(t.reached("a@x", ip), (false, false), "told once");
        assert!(t.start("a@x", None).is_err(), "the account is locked from anywhere");
        // Spraying other accounts from the same address.
        for i in 0..(PER_CLIENT - PER_ACCOUNT) {
            assert!(t.start(&format!("u{i}@x"), ip).is_ok());
        }
        assert_eq!(t.reached("u1@x", ip), (false, true));
        assert!(t.start("c@x", ip).is_err(), "the client is locked");
        assert!(t.start("c@x", Some("198.51.100.1".parse().unwrap())).is_ok());
        t.succeeded("a@x", ip);
        assert!(t.start("a@x", None).is_ok());
        assert!(t.start("d@x", ip).is_ok(), "a success doesn't count against the client");
    }

    #[test]
    fn a_full_table_keeps_lockouts() {
        // Given a locked account, and many others that failed once since
        let t = Throttle::default();
        for _ in 0..PER_ACCOUNT {
            t.start("locked@x", None).unwrap();
        }
        for i in 0..99 {
            t.start(&format!("u{i}@x"), None).unwrap();
        }
        // When there is no room for more
        let mut counts = t.counts.lock().unwrap();
        counts.clean(100);
        // Then the oldest of those go, and the lockout stays
        assert_eq!(counts.all.len(), 90);
        assert!(counts.all.contains_key("account:locked@x") && counts.all.contains_key("account:u98@x"));
        assert!(!counts.all.contains_key("account:u0@x"));
        // And with room, nothing does
        counts.clean(100);
        assert_eq!(counts.all.len(), 90);
    }

    #[test]
    fn unchecked_sign_ins_dont_count_and_a_v6_network_is_one_client() {
        let t = Throttle::default();
        for _ in 0..100 {
            assert!(t.start("a@x", None).is_ok());
            t.unchecked("a@x", None);
        }
        for i in 0..PER_CLIENT {
            assert!(t.start(&format!("u{i}@x"), Some(format!("2001:db8:1:2::{i:x}").parse().unwrap())).is_ok());
        }
        assert!(t.start("b@x", Some("2001:db8:1:2:ffff::1".parse().unwrap())).is_err());
        assert!(t.start("b@x", Some("2001:db8:1:3::1".parse().unwrap())).is_ok());
        assert_eq!(client_key("::ffff:203.0.113.9".parse().unwrap()), "203.0.113.9".parse::<IpAddr>().unwrap());
    }
}
