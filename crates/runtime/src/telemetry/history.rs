//! The request log: every request of every app, without headers (like
//! Cloudflare's default HTTP request fields). Kept here until the node's next
//! report sends it to the deploy service, which keeps 7 days.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use super::recent::Request;

/// Requests waiting for a report. More than this between two reports (the
/// service is down, or a flood) are dropped and counted.
const MAX_WAITING: usize = 50_000;

static DROPPED: AtomicU64 = AtomicU64::new(0);

fn waiting() -> &'static Mutex<Vec<Request>> {
    static W: OnceLock<Mutex<Vec<Request>>> = OnceLock::new();
    W.get_or_init(Default::default)
}

pub fn push(r: Request) {
    let mut w = waiting().lock().unwrap();
    if w.len() < MAX_WAITING {
        w.push(r);
    } else {
        DROPPED.fetch_add(1, Ordering::Relaxed);
    }
}

/// Everything waiting, and how many were dropped since the last take.
pub fn take() -> (Vec<Request>, u64) {
    (std::mem::take(&mut *waiting().lock().unwrap()), DROPPED.swap(0, Ordering::Relaxed))
}

/// Puts back what a failed report didn't send (in front of newer ones).
pub fn put_back(mut old: Vec<Request>) {
    let mut w = waiting().lock().unwrap();
    old.append(&mut w);
    let over = old.len().saturating_sub(MAX_WAITING);
    if over > 0 {
        DROPPED.fetch_add(over as u64, Ordering::Relaxed);
        old.drain(..over);
    }
    *w = old;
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
        let (sent, dropped) = take();
        assert_eq!((sent.len(), dropped), (2, 0));
        push(req("3"));
        put_back(sent); // the report failed
        let ids: Vec<String> = take().0.into_iter().map(|r| r.id).collect();
        assert_eq!(ids, ["1", "2", "3"], "oldest first");
    }
}
