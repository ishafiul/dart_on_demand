//! `[rate_limit]`: how many requests a minute an app takes, from one visitor
//! and from all of them, counted in this node's memory.
//!
//! Each count is one number: when its allowance is full again. A request
//! moves that a little later (a minute / the limit), and is refused if it
//! would be over a minute away. So a full minute's requests may come at once,
//! and after that they come back evenly.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use store::settings::RateLimit;

const MINUTE: u64 = 60_000_000_000;
const SECOND: u64 = 1_000_000_000;
/// Visitors counted at once per app; more are let through uncounted, and only
/// the app's own limit holds them.
const MOST_VISITORS: usize = 100_000;

#[derive(Default)]
pub struct Rate {
    app: AtomicU64,
    visitors: Mutex<Visitors>,
}

#[derive(Default)]
struct Visitors {
    full_at: HashMap<IpAddr, u64>,
    /// Forget those with a full allowance when there are this many, but not
    /// before `next`: with many active ones it would find few to forget.
    at: usize,
    next: u64,
}

/// `bandwidth`: the bytes an app sends to visitors, all its answers together.
#[derive(Default)]
pub struct Pace(AtomicU64);

impl Pace {
    /// Counts `bytes` sent at `now`, and says how long to wait before sending
    /// more. A second's worth may go at once.
    pub fn sent(&self, bytes: usize, per_second: u64, now: u64) -> Duration {
        let takes = (bytes as u128 * u128::from(SECOND) / u128::from(per_second.max(1))) as u64;
        let until = |done: u64| done.max(now) + takes;
        let before = self.0.update(Ordering::Relaxed, Ordering::Relaxed, until);
        Duration::from_nanos(until(before).saturating_sub(now + SECOND))
    }
}

/// Which limit a request is over, and when to try again.
#[derive(Debug, PartialEq)]
pub struct Over {
    pub whose: &'static str,
    pub retry: Duration,
}

/// One more request at `now`, against a count that's full again at `full_at`.
fn take(full_at: u64, now: u64, limit: u32) -> Result<u64, Duration> {
    let new = full_at.max(now) + MINUTE / u64::from(limit);
    match new.checked_sub(now + MINUTE) {
        Some(early) if early > 0 => Err(Duration::from_nanos(early)),
        _ => Ok(new),
    }
}

/// An IPv6 visitor has a whole /64 network, and could use each address in it.
fn visitor(ip: IpAddr) -> IpAddr {
    match ip.to_canonical() {
        IpAddr::V6(v6) => {
            let s = v6.segments();
            IpAddr::from([s[0], s[1], s[2], s[3], 0, 0, 0, 0])
        }
        v4 => v4,
    }
}

impl Rate {
    /// Counts one request from `ip` at `now` (nanoseconds, any start), or
    /// says which limit it is over. One over its visitor's limit doesn't count
    /// for the app.
    pub fn take(&self, rules: &RateLimit, ip: Option<IpAddr>, now: u64) -> Result<(), Over> {
        if let (Some(limit), Some(ip)) = (rules.visitor, ip) {
            let mut v = self.visitors.lock().unwrap();
            v.take(visitor(ip), now, limit).map_err(|retry| Over { whose: "visitor", retry })?;
        }
        let Some(limit) = rules.app else { return Ok(()) };
        let mut refused = Duration::ZERO;
        let taken = self.app.try_update(Ordering::Relaxed, Ordering::Relaxed, |full_at| {
            take(full_at, now, limit).map_err(|r| refused = r).ok()
        });
        taken.map(drop).map_err(|_| Over { whose: "app", retry: refused })
    }
}

impl Visitors {
    fn take(&mut self, ip: IpAddr, now: u64, limit: u32) -> Result<(), Duration> {
        if let Some(full_at) = self.full_at.get_mut(&ip) {
            *full_at = take(*full_at, now, limit)?;
            return Ok(());
        }
        if self.full_at.len() >= self.at.max(1000) && now >= self.next {
            self.full_at.retain(|_, full_at| *full_at > now);
            self.at = self.full_at.len() * 2;
            self.next = now + SECOND;
        }
        if self.full_at.len() < MOST_VISITORS {
            self.full_at.insert(ip, take(0, now, limit)?);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules(visitor: Option<u32>, app: Option<u32>) -> RateLimit {
        RateLimit { visitor, app }
    }

    fn ip(s: &str) -> Option<IpAddr> {
        Some(s.parse().unwrap())
    }

    #[test]
    fn a_visitor_gets_a_minutes_requests_and_then_one_at_a_time() {
        let (r, rules, a) = (Rate::default(), rules(Some(60), None), ip("203.0.113.9"));
        let t = 5 * SECOND;
        for _ in 0..60 {
            assert_eq!(r.take(&rules, a, t), Ok(()));
        }
        assert_eq!(r.take(&rules, a, t), Err(Over { whose: "visitor", retry: Duration::from_secs(1) }));
        // Others aren't affected, and a refused try doesn't count.
        assert_eq!(r.take(&rules, ip("203.0.113.10"), t), Ok(()));
        assert_eq!(r.take(&rules, a, t + SECOND), Ok(()));
        assert!(r.take(&rules, a, t + SECOND).is_err());
        // After a quiet minute the whole allowance is back, not more.
        let later = t + 3 * MINUTE;
        assert_eq!((0..100).filter(|_| r.take(&rules, a, later).is_ok()).count(), 60);
    }

    #[test]
    fn the_app_has_its_own_limit() {
        let (r, rules) = (Rate::default(), rules(Some(2), Some(3)));
        let ok = |s| r.take(&rules, ip(s), 0).map_err(|o| o.whose);
        assert_eq!((ok("10.0.0.1"), ok("10.0.0.1")), (Ok(()), Ok(())));
        assert_eq!(ok("10.0.0.1"), Err("visitor"));
        assert_eq!(ok("10.0.0.2"), Ok(()));
        assert_eq!(ok("10.0.0.3"), Err("app"));
        // Nothing set: no limit.
        assert!((0..9).all(|_| r.take(&RateLimit::default(), ip("10.0.0.1"), 0).is_ok()));
    }

    #[test]
    fn answers_share_the_bandwidth() {
        let (p, rate) = (Pace::default(), 1_000_000);
        assert_eq!(p.sent(1_000_000, rate, 0), Duration::ZERO);
        assert_eq!(p.sent(500_000, rate, 0), Duration::from_millis(500));
        assert_eq!(p.sent(500_000, rate, 0), Duration::from_secs(1));
        // Two seconds' worth went out; quiet time isn't saved up past one.
        assert_eq!(p.sent(1_000_000, rate, 9 * SECOND), Duration::ZERO);
        assert_eq!(p.sent(100_000, rate, 9 * SECOND), Duration::from_millis(100));
    }

    #[test]
    fn an_ipv6_network_is_one_visitor() {
        let (r, rules) = (Rate::default(), rules(Some(1), None));
        assert!(r.take(&rules, ip("2001:db8::1"), 0).is_ok());
        assert!(r.take(&rules, ip("2001:db8::2"), 0).is_err());
        assert!(r.take(&rules, ip("2001:db8:0:1::1"), 0).is_ok());
        assert!(r.take(&rules, ip("::ffff:10.0.0.1"), 0).is_ok());
        assert!(r.take(&rules, ip("::ffff:10.0.0.2"), 0).is_ok());
        assert!(r.take(&rules, ip("10.0.0.2"), 0).is_err());
    }

    #[test]
    fn visitors_are_forgotten_and_never_too_many() {
        let (r, rules) = (Rate::default(), rules(Some(60), None));
        let from = |n: u32| Some(IpAddr::from(n.to_be_bytes()));
        for n in 0..(MOST_VISITORS as u32 + 5000) {
            assert!(r.take(&rules, from(n), 0).is_ok());
        }
        assert_eq!(r.visitors.lock().unwrap().full_at.len(), MOST_VISITORS);
        assert!(r.take(&rules, from(1), 2 * MINUTE).is_ok());
        assert!(r.take(&rules, from(u32::MAX), 2 * MINUTE).is_ok());
        assert_eq!(r.visitors.lock().unwrap().full_at.len(), 2);
    }
}
