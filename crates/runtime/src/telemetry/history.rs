//! The request log: every request of every app, without headers (like
//! Cloudflare's default HTTP request fields). Kept here until the node's next
//! report sends it to the deploy service, which keeps 7 days.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use super::recent::{cut, Request};

/// Requests waiting for a report. More than this between two reports (the
/// service is down, or a flood) are dropped and counted.
const MAX_WAITING: usize = 50_000;
/// Or more than this many bytes of them.
const MAX_WAITING_BYTES: usize = 32 << 20;
/// Longer paths (with their query) are cut: visitors choose them.
const MAX_PATH: usize = 2048;

static DROPPED: AtomicU64 = AtomicU64::new(0);

#[derive(Default)]
struct Waiting {
    requests: VecDeque<Request>,
    /// Their sizes together.
    bytes: usize,
}

fn waiting() -> &'static Mutex<Waiting> {
    static W: OnceLock<Mutex<Waiting>> = OnceLock::new();
    W.get_or_init(Default::default)
}

pub fn push(mut r: Request) {
    cut(&mut r.path, MAX_PATH);
    let mut w = waiting().lock().unwrap();
    let size = r.size();
    if w.requests.len() < MAX_WAITING && w.bytes + size <= MAX_WAITING_BYTES {
        w.bytes += size;
        w.requests.push_back(r);
    } else {
        DROPPED.fetch_add(1, Ordering::Relaxed);
    }
}

/// The oldest waiting requests, at most `max_bytes` of JSON, and how many
/// were dropped since the last take. The rest wait for the next report.
pub fn take(max_bytes: usize) -> (Vec<Request>, u64) {
    let mut w = waiting().lock().unwrap();
    let (mut out, mut total) = (Vec::new(), 0);
    while let Some(size) = w.requests.front().map(Request::size).filter(|size| total + size <= max_bytes) {
        total += size;
        out.extend(w.requests.pop_front());
    }
    w.bytes -= total;
    (out, DROPPED.swap(0, Ordering::Relaxed))
}

/// Are requests waiting?
pub fn any() -> bool {
    !waiting().lock().unwrap().requests.is_empty()
}

/// Puts back what a failed report didn't send (in front of newer ones). Over
/// the limits, the oldest are dropped.
pub fn put_back(old: Vec<Request>) {
    let mut w = waiting().lock().unwrap();
    for r in old.into_iter().rev() {
        w.bytes += r.size();
        w.requests.push_front(r);
    }
    while w.requests.len() > MAX_WAITING || w.bytes > MAX_WAITING_BYTES {
        let Some(r) = w.requests.pop_front() else { break };
        w.bytes -= r.size();
        DROPPED.fetch_add(1, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(id: &str) -> Request {
        Request {
            id: id.into(),
            app: "a".into(),
            seq: 0,
            at: 0,
            method: "GET".into(),
            path: "/".into(),
            status: 200,
            micros: 1,
            cpu_micros: None,
            mem_bytes: None,
            note: String::new(),
            client_ip: None,
            http_version: None,
            host: None,
            user_agent: None,
            referer: None,
            country: None,
            request_bytes: None,
            response_bytes: 0,
            content_type: None,
            request_headers: Vec::new(),
            response_headers: Vec::new(),
        }
    }

    #[test]
    fn waits_for_the_next_report() {
        push(req("1"));
        push(req("2"));
        let (sent, dropped) = take(usize::MAX);
        assert_eq!((sent.len(), dropped), (2, 0));
        push(req("3"));
        put_back(sent); // the report failed
        let ids: Vec<String> = take(usize::MAX).0.into_iter().map(|r| r.id).collect();
        assert_eq!(ids, ["1", "2", "3"], "oldest first");

        // A report takes only what fits; the rest wait for the next one.
        for i in 0..100 {
            let mut r = req(&i.to_string());
            r.path = "\"".repeat(5_000); // two bytes each in JSON
            push(r);
        }
        let (first, _) = take(100_000);
        assert!(!first.is_empty() && first.len() < 100);
        assert!(serde_json::to_vec(&first).unwrap().len() <= 100_000);
        assert_eq!(first.len() + take(usize::MAX).0.len(), 100);
        assert!(!any());
    }
}
