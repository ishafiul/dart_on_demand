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
    /// Sent again after a report that failed, it's stored only once.
    pub id: String,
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
    /// The process sampled while it ran (every report, 1 to 2 s): how many
    /// times, and the sums and peaks of CPU (hundredths of a percent of one
    /// core) and memory (bytes). None while the app sleeps.
    pub samples: u64,
    pub cpu_centi_sum: u64,
    pub cpu_centi_max: u64,
    pub mem_sum: u64,
    pub mem_max: u64,
}

/// One app's requests since the node started, for `/metrics`.
#[derive(Clone, Default, Debug)]
pub struct Total {
    /// 2xx, 3xx, 4xx and 5xx.
    pub by_status: [u64; 4],
    pub latency: [u64; BUCKETS_US.len() + 1],
    pub micros: u64,
}

#[derive(Default)]
struct State {
    totals: HashMap<String, Total>,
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

/// `app`'s current minute, the last one closed if it's over.
fn current<'a>(s: &'a mut State, app: &str) -> &'a mut Minute {
    let minute = now_minute();
    if s.open.get(app).is_some_and(|m| m.minute != minute) {
        let old = s.open.remove(app).unwrap();
        s.done.push(old);
    }
    s.open.entry(app.to_string()).or_insert_with(|| Minute {
        id: crate::proxy::reqlog::unique_id(),
        app: app.to_string(),
        minute,
        latency: vec![0; BUCKETS_US.len() + 1],
        ..Minute::default()
    })
}

/// One sample of `app`'s running process: CPU (percent of one core) and
/// memory (bytes).
pub fn sample(app: &str, cpu_percent: f32, mem_bytes: u64) {
    let mut s = state().lock().unwrap();
    let m = current(&mut s, app);
    let cpu = (cpu_percent.max(0.0) * 100.0).round() as u64;
    m.samples += 1;
    m.cpu_centi_sum += cpu;
    m.cpu_centi_max = m.cpu_centi_max.max(cpu);
    m.mem_sum += mem_bytes;
    m.mem_max = m.mem_max.max(mem_bytes);
}

/// Counts one finished request of `app`.
/// `path`: None if the app's settings keep requests out of the log; then only
/// the numbers count.
pub fn record(app: &str, path: Option<&str>, status: u16, micros: u64, cold: bool, cpu_micros: Option<u64>) {
    let mut s = state().lock().unwrap();
    let m = current(&mut s, app);
    m.requests += 1;
    match status {
        // A 101 is a WebSocket that opened.
        100..=299 => m.s2xx += 1,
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
    let State { totals, open, .. } = &mut *s;
    // Not `entry`: that would copy the name for every request.
    let t = match totals.get_mut(app) {
        Some(t) => t,
        None => totals.entry(app.to_string()).or_default(),
    };
    t.by_status[usize::from(status / 100).clamp(2, 5) - 2] += 1;
    t.latency[b] += 1;
    t.micros += micros;
    let Some(m) = open.get_mut(app) else { return };
    let Some(path) = path else {
        m.other_paths += 1;
        return;
    };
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

impl Minute {
    /// At most how big it is in a report, as JSON.
    fn size(&self) -> usize {
        1024 + 2 * self.app.len() + self.paths.keys().map(|p| 2 * p.len() + 24).sum::<usize>()
    }
}

/// Each app's requests since the node started.
pub fn totals() -> HashMap<String, Total> {
    state().lock().unwrap().totals.clone()
}

/// Minutes that are over, oldest first, at most `max_bytes` of JSON; the
/// rest wait for the next report. They're gone from here after this.
pub fn take_finished(max_bytes: usize) -> Vec<Minute> {
    let minute = now_minute();
    let mut s = state().lock().unwrap();
    let ended: Vec<String> = s.open.iter().filter(|(_, m)| m.minute < minute).map(|(a, _)| a.clone()).collect();
    for a in ended {
        let m = s.open.remove(&a).unwrap();
        s.done.push(m);
    }
    let mut out = std::mem::take(&mut s.done);
    out.sort_by_key(|m| m.minute);
    let mut total = 0;
    let fit = out.iter().take_while(|m| {
        total += m.size();
        total <= max_bytes
    });
    let fit = fit.count();
    s.done = out.split_off(fit);
    out
}

/// Ends the current minutes too: the node is stopping. The next one counts
/// the rest of the minute.
pub fn finish() {
    let mut s = state().lock().unwrap();
    let State { open, done, .. } = &mut *s;
    done.extend(open.drain().map(|(_, m)| m));
}

/// Are finished minutes waiting?
pub fn any() -> bool {
    !state().lock().unwrap().done.is_empty()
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
        record("t_app", Some("/orders?page=2"), 200, 800, true, Some(300));
        record("t_app", Some("/orders"), 503, 30_000, false, None);
        record("t_app", Some("/health"), 200, 3_000_000, false, Some(100));
        let mut s = state().lock().unwrap();
        let m = s.open.get_mut("t_app").unwrap();
        m.minute -= 60; // pretend it's over
        drop(s);
        let done: Vec<Minute> = take_finished(usize::MAX).into_iter().filter(|m| m.app == "t_app").collect();
        let m = &done[0];
        assert!(!m.id.is_empty());
        let t = totals().remove("t_app").unwrap();
        assert_eq!((t.by_status, t.micros, t.latency[5]), ([2, 0, 0, 1], 3_030_800, 1), "these stay");
        assert_eq!((m.requests, m.s2xx, m.s5xx, m.cold_starts), (3, 2, 1, 1));
        assert_eq!((m.cpu_micros, m.cpu_samples), (400, 2));
        assert_eq!(m.paths.get("/orders"), Some(&2), "the query doesn't count");
        assert_eq!((m.latency[0], m.latency[5], m.latency[11]), (1, 1, 1), "≤1 ms, ≤50 ms, ≤5 s");
        assert!(take_finished(usize::MAX).iter().all(|m| m.app != "t_app"), "sent once");
    }

    #[test]
    fn an_opened_websocket_is_no_error() {
        record("t_ws", Some("/ws"), 101, 800, false, None);
        let s = state().lock().unwrap();
        let m = &s.open["t_ws"];
        assert_eq!((m.requests, m.s2xx, m.s5xx), (1, 1, 0));
    }

    #[test]
    fn samples_cpu_and_memory() {
        sample("t_sampled", 12.5, 40 << 20);
        sample("t_sampled", 50.0, 60 << 20);
        let mut s = state().lock().unwrap();
        let m = s.open.get_mut("t_sampled").unwrap();
        assert_eq!((m.samples, m.cpu_centi_sum, m.cpu_centi_max), (2, 6250, 5000));
        assert_eq!((m.mem_sum, m.mem_max), (100 << 20, 60 << 20));
        assert_eq!(m.requests, 0, "a minute with samples but no requests");
    }
}
