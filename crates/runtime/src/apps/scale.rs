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
/// Saturated: the copies use at least this share. Then how much more they
/// would use is unknown, so copies grow by half (at least one) at a time.
const FULL: f64 = 0.95;
/// Otherwise growing aims for each copy to be this busy.
const TARGET: f64 = 0.6;
/// Quiet: one copy fewer would be at most this busy (`TARGET`, so it doesn't
/// grow right back)...
const COLD: f64 = 0.6;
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
    /// Why it last didn't grow when it wanted to, so the log says it once.
    pub held: Option<&'static str>,
}

impl Scale {
    /// Takes the open copies' CPU time now and the app's request count.
    /// Returns the cores they used since the last look, each counted up to
    /// `per_copy` (Dart's garbage collector runs on other threads, so a busy
    /// copy can use more than the one its requests run on), and whether the
    /// app served requests meanwhile; None on the first look.
    pub fn observe(&mut self, now: Instant, cpu: Vec<(u32, u64)>, requests: u64, per_copy: f64) -> Option<(f64, bool)> {
        let (prev, at, prev_requests) = (std::mem::replace(&mut self.cpu, cpu), self.at.replace(now), self.requests);
        self.requests = requests;
        let secs = now.duration_since(at?).as_secs_f64();
        if secs <= 0.0 {
            return None;
        }
        let busy: f64 = self
            .cpu
            .iter()
            .filter_map(|(pid, us)| prev.iter().find(|(p, _)| p == pid).map(|(_, before)| us.saturating_sub(*before)))
            .map(|us| (us as f64 / 1e6 / secs).min(per_copy))
            .sum();
        Some((busy, requests > prev_requests))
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
                let want = if busy >= FULL * per_copy * open as f64 {
                    open + open.div_ceil(2)
                } else {
                    (busy / (per_copy * TARGET)).ceil() as usize
                };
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
        assert_eq!(s.observe(t0, vec![(10, 1_000_000)], 5, 1.0), None);
        // 0.45 s of CPU in 0.5 s: 0.9 cores, and requests came in.
        let (busy, served) = s.observe(t0 + Duration::from_millis(500), vec![(10, 1_450_000)], 9, 1.0).unwrap();
        assert!((busy - 0.9).abs() < 1e-9);
        assert!(served);
        // A new copy counts from its second look; no new requests.
        let (busy, served) = s.observe(t0 + Duration::from_secs(1), vec![(10, 1_450_000), (11, 300_000)], 9, 1.0).unwrap();
        assert_eq!(busy, 0.0);
        assert!(!served);
        // 0.7 s of CPU in 0.5 s (garbage collector threads): counted as 1 core.
        let (busy, _) = s.observe(t0 + Duration::from_millis(1500), vec![(10, 2_150_000), (11, 300_000)], 9, 1.0).unwrap();
        assert_eq!(busy, 1.0);
    }

    #[test]
    fn grows_by_half_while_saturated() {
        let mut s = Scale::default();
        assert_eq!(s.decide(1.0, true, 1, 1.0, 8), Step::Hold);
        assert_eq!(s.decide(1.0, true, 1, 1.0, 8), Step::Grow(1));
        assert_eq!(s.decide(2.0, true, 2, 1.0, 8), Step::Hold);
        assert_eq!(s.decide(2.0, true, 2, 1.0, 8), Step::Grow(1));
        assert_eq!(s.decide(3.0, true, 3, 1.0, 8), Step::Hold);
        assert_eq!(s.decide(3.0, true, 3, 1.0, 8), Step::Grow(2));
        // Capped at max.
        assert_eq!(s.decide(5.0, true, 5, 1.0, 6), Step::Hold);
        assert_eq!(s.decide(5.0, true, 5, 1.0, 6), Step::Grow(1));
        assert_eq!(s.decide(6.0, true, 6, 1.0, 6), Step::Hold);
        assert_eq!(s.decide(6.0, true, 6, 1.0, 6), Step::Hold);
    }

    #[test]
    fn grows_to_fit_when_not_saturated() {
        let mut s = Scale::default();
        // 2 copies at 85%: the demand is known, 1.7 / 0.6 -> 3 copies.
        assert_eq!(s.decide(1.7, true, 2, 1.0, 8), Step::Hold);
        assert_eq!(s.decide(1.7, true, 2, 1.0, 8), Step::Grow(1));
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
        // 4 copies using 1.7 cores: 3 copies would be 57% busy.
        for _ in 0..COLD_TICKS - 1 {
            assert_eq!(s.decide(1.7, true, 4, 1.0, 4), Step::Hold);
        }
        assert_eq!(s.decide(1.7, true, 4, 1.0, 4), Step::Shrink);
        // 3 copies at 1.5 cores: 2 would be 75% busy, keep all 3.
        for _ in 0..COLD_TICKS * 2 {
            assert_eq!(s.decide(1.5, true, 3, 1.0, 4), Step::Hold);
        }
        // One copy never shrinks.
        for _ in 0..COLD_TICKS * 2 {
            assert_eq!(s.decide(0.0, false, 1, 1.0, 4), Step::Hold);
        }
    }
}
