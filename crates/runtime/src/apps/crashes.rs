//! An app that keeps crashing isn't started again at once each time: the
//! first crashes in a row cost nothing, then each start waits longer than the
//! one before, up to [`MOST`]. Requests get a quick 503 meanwhile, and the
//! machine's CPU goes to the other apps.
//!
//! The wait is short enough that visitors who can crash an app gain little
//! by it, and a new version, or changed secrets, start at once.

use std::time::{Duration, Instant};

use serde::Serialize;

/// Crashes in a row before a start waits.
const FREE: u32 = 2;
/// The longest wait. Each is twice the one before, from a second.
const MOST: Duration = Duration::from_secs(30);
/// A process that ran this long was well: its crash is the first in a row.
const WELL: Duration = Duration::from_secs(10);
/// Crashes further apart than this have nothing to do with each other.
const APART: Duration = Duration::from_secs(600);

/// An app's crashes in a row, failed starts among them.
#[derive(Default)]
pub struct Crashes(Option<Row>);

struct Row {
    /// The version that crashed.
    version: Option<String>,
    count: u32,
    last: Instant,
    /// No start before.
    until: Instant,
    why: String,
}

/// What the console shows of an app that keeps crashing.
#[derive(Serialize, Debug, PartialEq)]
pub struct Crashing {
    pub in_a_row: u32,
    /// The last one's reason.
    pub why: String,
    /// Until it may start again; 0 while it runs, or when the next request
    /// starts it.
    pub wait_secs: u64,
}

impl Crashes {
    /// `version` crashed after running for `lived`, or didn't start (none).
    /// How long it waits now, if it does, and the crashes in a row.
    pub fn add(&mut self, now: Instant, version: Option<&str>, lived: Option<Duration>, why: &str) -> Option<(Duration, u32)> {
        let before = self.0.take().filter(|r| r.version.as_deref() == version && now.duration_since(r.last) < APART);
        let count = before.filter(|_| lived.is_none_or(|l| l < WELL)).map_or(0, |r| r.count) + 1;
        let wait = match count.checked_sub(FREE + 1) {
            Some(n) => MOST.min(Duration::from_secs(1 << n.min(10))),
            None => Duration::ZERO,
        };
        self.0 = Some(Row { version: version.map(str::to_string), count, last: now, until: now + wait, why: why.into() });
        (!wait.is_zero()).then_some((wait, count))
    }

    /// How long `version` still has to wait, and why.
    pub fn wait(&self, now: Instant, version: Option<&str>) -> Option<(Duration, &str)> {
        let r = self.0.as_ref().filter(|r| r.version.as_deref() == version && now < r.until)?;
        Some((r.until - now, &r.why))
    }

    /// It stopped as it should, or another version runs.
    pub fn clear(&mut self) {
        self.0 = None;
    }

    /// `running`: how long its process runs, if one does.
    pub fn report(&self, now: Instant, running: Option<Duration>) -> Option<Crashing> {
        let r = self.0.as_ref().filter(|r| r.count > FREE && now.duration_since(r.last) < APART)?;
        let wait = match running {
            Some(for_) if for_ >= WELL => return None,
            Some(_) => Duration::ZERO,
            None => r.until.saturating_duration_since(now),
        };
        Some(Crashing { in_a_row: r.count, why: r.why.clone(), wait_secs: wait.as_secs_f64().ceil() as u64 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: Duration = Duration::from_secs(1);

    #[test]
    fn waits_longer_each_time() {
        let (mut c, t0) = (Crashes::default(), Instant::now());
        let waits: Vec<u64> = (0..9).map(|_| c.add(t0, Some("a"), Some(S), "boom").map_or(0, |(w, _)| w.as_secs())).collect();
        assert_eq!(waits, [0, 0, 1, 2, 4, 8, 16, 30, 30]);
        assert_eq!(c.wait(t0 + 10 * S, Some("a")), Some((20 * S, "boom")));
        assert!(c.wait(t0 + 30 * S, Some("a")).is_none());
        assert!(c.wait(t0, Some("b")).is_none(), "another version starts at once");
        assert!(c.add(t0, Some("b"), None, "").is_none(), "and counts for itself");
    }

    #[test]
    fn a_process_that_was_well_starts_the_count_again() {
        let (mut c, t0) = (Crashes::default(), Instant::now());
        let mut crash = |at: Duration, lived| c.add(t0 + at, None, Some(lived), "").map(|(_, n)| n);
        for _ in 0..3 {
            crash(S, S);
        }
        assert_eq!(crash(S, S), Some(4));
        assert_eq!(crash(20 * S, WELL), None);
        assert_eq!((crash(21 * S, S), crash(22 * S, S)), (None, Some(3)));
        assert_eq!(crash(22 * S + APART, S), None, "long ago");
    }

    #[test]
    fn says_so_until_it_runs_well() {
        let (mut c, t0) = (Crashes::default(), Instant::now());
        c.add(t0, None, None, "no DATABASE_URL");
        c.add(t0, None, None, "no DATABASE_URL");
        assert_eq!(c.report(t0, None), None);
        c.add(t0, None, None, "no DATABASE_URL");
        assert_eq!(c.report(t0, None), Some(Crashing { in_a_row: 3, why: "no DATABASE_URL".into(), wait_secs: 1 }));
        assert_eq!(c.report(t0 + 5 * S, None).unwrap().wait_secs, 0);
        assert!(c.report(t0 + 5 * S, Some(S)).is_some() && c.report(t0 + 20 * S, Some(WELL)).is_none());
        c.clear();
        assert!(c.report(t0, None).is_none());
    }
}
