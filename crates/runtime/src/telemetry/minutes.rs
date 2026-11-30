//! Per-minute request summaries of each app, for the console's analytics:
//! counts by status, a latency histogram (for percentiles), cold starts, CPU
//! and the busiest paths. Every request is counted here; finished minutes go
//! to the deploy service with the node's report (`node::report`).

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;

/// Upper bounds of the latency buckets, in microseconds; the last bucket is
/// everything slower.
pub const BUCKETS_US: [u64; 13] =
    [1_000, 2_000, 5_000, 10_000, 25_000, 50_000, 100_000, 250_000, 500_000, 1_000_000, 2_500_000, 5_000_000, 10_000_000];
/// Distinct paths counted per app and minute; the rest go to `other_paths`.
const MAX_PATHS: usize = 50;
/// Paths are counted without their query and cut to this length.
const MAX_PATH: usize = 120;

/// One app's requests in one minute.
#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct Minute {
    pub app: String,
    /// Unix time of the minute's start, in seconds.
    pub minute: u64,
    pub requests: u64,
    pub s2xx: u64,
    pub s3xx: u64,
    pub s4xx: u64,
    pub s5xx: u64,
    pub cold_starts: u64,
    /// CPU time of the requests measured alone, and how many were.
    pub cpu_micros: u64,
    pub cpu_samples: u64,
    /// Requests per latency bucket (`BUCKETS_US`, plus one slower).
    pub latency: Vec<u64>,
    pub paths: HashMap<String, u64>,
    /// Requests whose path didn't fit in `paths`.
    pub other_paths: u64,
}

#[derive(Default)]
struct State {
    open: HashMap<String, Minute>,
    done: Vec<Minute>,
}

fn state() -> &'static Mutex<State> {
    static S: OnceLock<Mutex<State>> = OnceLock::new();
    S.get_or_init(Default::default)
}

fn now_minute() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) / 60 * 60
}

/// Counts one finished request of `app`.
pub fn record(app: &str, path: &str, status: u16, micros: u64, cold: bool, cpu_micros: Option<u64>) {
    let minute = now_minute();
    let mut s = state().lock().unwrap();
    if s.open.get(app).is_some_and(|m| m.minute != minute) {
        let old = s.open.remove(app).unwrap();
        s.done.push(old);
    }
    let m = s.open.entry(app.to_string()).or_insert_with(|| Minute {
        app: app.to_string(),
        minute,
        latency: vec![0; BUCKETS_US.len() + 1],
        ..Minute::default()
    });
    m.requests += 1;
    match status {
        200..=299 => m.s2xx += 1,
        300..=399 => m.s3xx += 1,
        400..=499 => m.s4xx += 1,
        _ => m.s5xx += 1,
    }
    if cold {
        m.cold_starts += 1;
    }
    if let Some(c) = cpu_micros {
        m.cpu_micros += c;
        m.cpu_samples += 1;
    }
    let b = BUCKETS_US.iter().position(|&up| micros <= up).unwrap_or(BUCKETS_US.len());
    m.latency[b] += 1;
    let mut p = path.split('?').next().unwrap_or("/");
    if p.len() > MAX_PATH {
        let mut cut = MAX_PATH;
        while !p.is_char_boundary(cut) {
            cut -= 1;
        }
        p = &p[..cut];
    }
    if let Some(n) = m.paths.get_mut(p) {
        *n += 1;
    } else if m.paths.len() < MAX_PATHS {
        m.paths.insert(p.to_string(), 1);
    } else {
        m.other_paths += 1;
    }
}

/// Minutes that are over, oldest first. They're gone from here after this.
pub fn take_finished() -> Vec<Minute> {
    let minute = now_minute();
    let mut s = state().lock().unwrap();
    let ended: Vec<String> = s.open.iter().filter(|(_, m)| m.minute < minute).map(|(a, _)| a.clone()).collect();
    for a in ended {
        let m = s.open.remove(&a).unwrap();
        s.done.push(m);
    }
    let mut out = std::mem::take(&mut s.done);
    out.sort_by_key(|m| m.minute);
    out
}

/// Puts minutes back (the report couldn't be sent), at most a day's worth.
pub fn put_back(mut minutes: Vec<Minute>) {
    let mut s = state().lock().unwrap();
    minutes.append(&mut s.done);
    let keep = minutes.len().saturating_sub(1440 * 50);
    s.done = minutes.split_off(keep);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_a_minute() {
        record("t_app", "/orders?page=2", 200, 800, true, Some(300));
        record("t_app", "/orders", 503, 30_000, false, None);
        record("t_app", "/health", 200, 3_000_000, false, Some(100));
        let mut s = state().lock().unwrap();
        let m = s.open.get_mut("t_app").unwrap();
        m.minute -= 60; // pretend it's over
        drop(s);
        let done: Vec<Minute> = take_finished().into_iter().filter(|m| m.app == "t_app").collect();
        let m = &done[0];
        assert_eq!((m.requests, m.s2xx, m.s5xx, m.cold_starts), (3, 2, 1, 1));
        assert_eq!((m.cpu_micros, m.cpu_samples), (400, 2));
        assert_eq!(m.paths.get("/orders"), Some(&2), "the query doesn't count");
        assert_eq!((m.latency[0], m.latency[5], m.latency[11]), (1, 1, 1), "≤1 ms, ≤50 ms, ≤5 s");
        assert!(take_finished().iter().all(|m| m.app != "t_app"), "sent once");
    }
}
