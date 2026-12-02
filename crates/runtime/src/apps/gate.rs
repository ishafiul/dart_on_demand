//! Requests in flight plus a "closed" bit, in one atomic.
//!
//! A request enters with one atomic add and backs out if the gate was closed.
//! The reaper closes an idle gate with compare_exchange(0 -> CLOSED), which
//! fails while any request is in flight, so a process is never stopped while a
//! request uses it, and the hot path takes no lock.
//!
//! Load shedding would go here: `try_enter` refusing above a limit.

use std::sync::atomic::{AtomicUsize, Ordering};

const CLOSED: usize = 1 << (usize::BITS - 1);

pub struct Gate(AtomicUsize);

impl Default for Gate {
    fn default() -> Self {
        Gate::new()
    }
}

impl Gate {
    /// A closed gate (no process yet).
    pub fn new() -> Gate {
        Gate(AtomicUsize::new(CLOSED))
    }

    /// Enters if open. Returns how many requests were already in flight.
    pub fn try_enter(&self) -> Option<usize> {
        let prev = self.0.fetch_add(1, Ordering::SeqCst);
        if prev & CLOSED == 0 {
            Some(prev)
        } else {
            self.0.fetch_sub(1, Ordering::SeqCst);
            None
        }
    }

    /// Enters whether open or not; only under the app's lock, right after it
    /// made sure the process runs. Returns how many were already in flight.
    pub fn enter(&self) -> usize {
        self.0.fetch_add(1, Ordering::SeqCst) & !CLOSED
    }

    pub fn leave(&self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }

    pub fn open(&self) {
        self.0.fetch_and(!CLOSED, Ordering::SeqCst);
    }

    /// Closes even with requests in flight (crash, shutdown).
    pub fn close(&self) {
        self.0.fetch_or(CLOSED, Ordering::SeqCst);
    }

    /// Closes only if open with nothing in flight.
    pub fn close_if_idle(&self) -> bool {
        self.0.compare_exchange(0, CLOSED, Ordering::SeqCst, Ordering::SeqCst).is_ok()
    }

    /// Requests in flight, if open: one load, for picking a copy.
    pub fn open_in_flight(&self) -> Option<usize> {
        let v = self.0.load(Ordering::SeqCst);
        (v & CLOSED == 0).then_some(v)
    }

    pub fn in_flight(&self) -> usize {
        self.0.load(Ordering::SeqCst) & !CLOSED
    }

    pub fn is_open(&self) -> bool {
        self.0.load(Ordering::SeqCst) & CLOSED == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_closed() {
        let g = Gate::new();
        assert!(!g.is_open());
        assert_eq!(g.try_enter(), None);
        assert_eq!(g.in_flight(), 0);
    }

    #[test]
    fn enter_and_leave_when_open() {
        let g = Gate::new();
        g.open();
        assert_eq!(g.try_enter(), Some(0));
        assert_eq!(g.try_enter(), Some(1));
        assert_eq!(g.in_flight(), 2);
        g.leave();
        g.leave();
        assert_eq!(g.in_flight(), 0);
    }

    #[test]
    fn idle_close_fails_while_busy() {
        let g = Gate::new();
        g.open();
        g.try_enter().unwrap();
        assert!(!g.close_if_idle());
        g.leave();
        assert!(g.close_if_idle());
        assert_eq!(g.try_enter(), None);
    }

    #[test]
    fn close_keeps_count_of_requests_in_flight() {
        let g = Gate::new();
        g.open();
        g.try_enter().unwrap();
        g.close(); // crash
        assert_eq!(g.try_enter(), None);
        assert_eq!(g.in_flight(), 1);
        g.leave();
        g.open(); // restarted
        assert_eq!(g.enter(), 0);
    }

    #[test]
    fn concurrent_enters_never_race_an_idle_close() {
        use std::sync::Arc;
        let g = Arc::new(Gate::new());
        g.open();
        let threads: Vec<_> = (0..8)
            .map(|_| {
                let g = g.clone();
                std::thread::spawn(move || {
                    let mut entered = 0;
                    for _ in 0..10_000 {
                        if g.try_enter().is_some() {
                            entered += 1;
                            g.leave();
                        }
                    }
                    entered
                })
            })
            .collect();
        let mut closed = false;
        while !closed {
            closed = g.close_if_idle();
        }
        // Once closed, nobody gets in, and the count settles at zero.
        for t in threads {
            t.join().unwrap();
        }
        assert_eq!(g.try_enter(), None);
        assert_eq!(g.in_flight(), 0);
    }
}
