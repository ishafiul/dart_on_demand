//! When to run more or fewer copies of an app.
//!
//! A Dart server runs its requests on one thread, so one copy of an app uses
//! about one core however many the machine has. The reaper looks at each
//! app's copies every tick: when their CPU stays near what they can use while
//! they serve requests, it starts more copies; when fewer copies would be
//! enough for a while, it retires the highest one. Requests go to the copy
//! with the fewest in flight (`App::try_enter`).

use std::time::Instant;

/// Busy: the copies use at least this share of the CPU they can use.
const HOT: f64 = 0.75;
/// For this many ticks in a row (the reaper's tick is 500 ms).
const HOT_TICKS: u32 = 2;
/// Growing aims for each copy to be this busy.
const TARGET: f64 = 0.6;
/// Quiet: one copy fewer would be at most this busy...
const COLD: f64 = 0.4;
/// ...for this many ticks in a row.
const COLD_TICKS: u32 = 20;

#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    Hold,
    /// Start this many more copies.
    Grow(usize),
    /// Retire one copy.
    Shrink,
}

#[derive(Default)]
pub struct Scale {
    /// CPU time of each open copy's process at the last look: (pid, µs).
    cpu: Vec<(u32, u64)>,
    at: Option<Instant>,
    requests: u64,
    hot: u32,
    cold: u32,
}

impl Scale {
    /// Takes the open copies' CPU time now and the app's request count.
    /// Returns the cores they used since the last look and whether the app
    /// served requests meanwhile; None on the first look.
    pub fn observe(&mut self, now: Instant, cpu: Vec<(u32, u64)>, requests: u64) -> Option<(f64, bool)> {
        let (prev, at, prev_requests) = (std::mem::replace(&mut self.cpu, cpu), self.at.replace(now), self.requests);
        self.requests = requests;
        let secs = now.duration_since(at?).as_secs_f64();
        if secs <= 0.0 {
            return None;
        }
        let used_us: u64 = self
            .cpu
            .iter()
            .filter_map(|(pid, us)| prev.iter().find(|(p, _)| p == pid).map(|(_, before)| us.saturating_sub(*before)))
            .sum();
        Some((used_us as f64 / 1e6 / secs, requests > prev_requests))
    }

    /// What to do with `open` copies that used `busy` cores, each able to
    /// use `per_copy` cores, with at most `max` copies.
    pub fn decide(&mut self, busy: f64, served: bool, open: usize, per_copy: f64, max: usize) -> Step {
        if open == 0 {
            self.reset();
            return Step::Hold;
        }
        if served && busy >= HOT * per_copy * open as f64 {
            self.cold = 0;
            self.hot += 1;
            if self.hot >= HOT_TICKS && open < max {
                self.hot = 0;
                let want = (busy / (per_copy * TARGET)).ceil() as usize;
                return Step::Grow(want.clamp(open + 1, max) - open);
            }
        } else if open > 1 && busy <= COLD * per_copy * (open - 1) as f64 {
            self.hot = 0;
            self.cold += 1;
            if self.cold >= COLD_TICKS {
                self.cold = 0;
                return Step::Shrink;
            }
        } else {
            self.hot = 0;
            self.cold = 0;
        }
        Step::Hold
    }

    /// Nothing runs: start over.
    pub fn reset(&mut self) {
        *self = Scale::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn measures_cores_used_between_looks() {
        let mut s = Scale::default();
        let t0 = Instant::now();
        assert_eq!(s.observe(t0, vec![(10, 1_000_000)], 5), None);
        // 0.45 s of CPU in 0.5 s: 0.9 cores, and requests came in.
        let (busy, served) = s.observe(t0 + Duration::from_millis(500), vec![(10, 1_450_000)], 9).unwrap();
        assert!((busy - 0.9).abs() < 1e-9);
        assert!(served);
        // A new copy counts from its second look; no new requests.
        let (busy, served) = s.observe(t0 + Duration::from_secs(1), vec![(10, 1_450_000), (11, 300_000)], 9).unwrap();
        assert_eq!(busy, 0.0);
        assert!(!served);
    }

    #[test]
    fn grows_after_a_busy_second() {
        let mut s = Scale::default();
        assert_eq!(s.decide(0.95, true, 1, 1.0, 4), Step::Hold);
        // Saturated: 0.95 cores / 0.6 per copy -> 2 copies.
        assert_eq!(s.decide(0.95, true, 1, 1.0, 4), Step::Grow(1));
        // Two saturated copies: 2.2 / 0.6 -> 4, capped at max.
        assert_eq!(s.decide(2.2, true, 2, 1.0, 4), Step::Hold);
        assert_eq!(s.decide(2.2, true, 2, 1.0, 4), Step::Grow(2));
        assert_eq!(s.decide(3.9, true, 4, 1.0, 4), Step::Hold);
        assert_eq!(s.decide(3.9, true, 4, 1.0, 4), Step::Hold);
    }

    #[test]
    fn busy_without_requests_or_with_a_cpu_limit() {
        let mut s = Scale::default();
        // Background work, no requests: stays one copy.
        for _ in 0..5 {
            assert_eq!(s.decide(1.0, false, 1, 1.0, 4), Step::Hold);
        }
        // cpu = 0.5: half a core is all one copy gets.
        assert_eq!(s.decide(0.45, true, 1, 0.5, 4), Step::Hold);
        assert_eq!(s.decide(0.45, true, 1, 0.5, 4), Step::Grow(1));
    }

    #[test]
    fn a_dip_resets_the_count() {
        let mut s = Scale::default();
        assert_eq!(s.decide(0.95, true, 1, 1.0, 4), Step::Hold);
        assert_eq!(s.decide(0.5, true, 1, 1.0, 4), Step::Hold);
        assert_eq!(s.decide(0.95, true, 1, 1.0, 4), Step::Hold);
        assert_eq!(s.decide(0.95, true, 1, 1.0, 4), Step::Grow(1));
    }

    #[test]
    fn shrinks_after_ten_quiet_seconds() {
        let mut s = Scale::default();
        // 3 copies using 0.7 cores: 2 copies would be 35% busy.
        for _ in 0..COLD_TICKS - 1 {
            assert_eq!(s.decide(0.7, true, 3, 1.0, 4), Step::Hold);
        }
        assert_eq!(s.decide(0.7, true, 3, 1.0, 4), Step::Shrink);
        // Two copies at 1.0 cores: one would be 100% busy, keep both.
        for _ in 0..COLD_TICKS * 2 {
            assert_eq!(s.decide(1.0, true, 2, 1.0, 4), Step::Hold);
        }
        // One copy never shrinks.
        for _ in 0..COLD_TICKS * 2 {
            assert_eq!(s.decide(0.0, false, 1, 1.0, 4), Step::Hold);
        }
    }
}
