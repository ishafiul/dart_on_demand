//! One `req` line per request: after the response body has been fully sent,
//! or right away for errors. For a request that ran alone in its process, it
//! also shows that process's CPU time and memory change.

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Instant;

use crate::apps::App;
use crate::config::ReqLogLevel;
use crate::telemetry::format::{mb, ms};
use crate::telemetry::log::{log, paint, Event};
use crate::telemetry::procstat::{sample, Usage};

pub struct ReqLog {
    pub level: ReqLogLevel,
    pub t0: Instant,
    pub method: hyper::Method,
    pub path: Option<hyper::http::uri::PathAndQuery>,
    pub status: u16,
    pub note: String,
    /// Set when the request started alone in its process (and is measured).
    pub proc: Option<Measured>,
}

pub struct Measured {
    pub app: Arc<App>,
    pub pid: u32,
    pub before: Usage,
    /// The app's `started_reqs` after this request entered.
    pub seq: u64,
}

impl ReqLog {
    pub fn new<B>(level: ReqLogLevel, req: &hyper::Request<B>) -> ReqLog {
        ReqLog {
            level,
            t0: Instant::now(),
            method: req.method().clone(),
            path: req.uri().path_and_query().cloned(),
            status: 0,
            note: String::new(),
            proc: None,
        }
    }

    /// Should requests be measured (sampled) at all?
    pub fn measures(&self) -> bool {
        self.level == ReqLogLevel::All
    }

    pub fn write(&self, app: &str) {
        match self.level {
            ReqLogLevel::Off => return,
            ReqLogLevel::Errors if self.status < 400 => return,
            _ => {}
        }
        use std::fmt::Write;
        let wall = self.t0.elapsed();
        let path = self.path.as_ref().map(|p| p.as_str()).unwrap_or("/");
        let mut msg = String::with_capacity(96);
        if self.status >= 400 {
            msg.push_str(&paint("31", &self.status.to_string()));
        } else {
            let _ = write!(msg, "{}", self.status);
        }
        let _ = write!(msg, "  {} {path}  {}", self.method, ms(wall));
        let measured = self.proc.as_ref().and_then(|p| {
            let alone = p.app.counters.started_reqs.load(Ordering::SeqCst) == p.seq && p.app.in_flight() <= 1;
            alone.then(|| sample(p.pid).map(|after| (p.before, after))).flatten()
        });
        match measured {
            Some((before, after)) => {
                let cpu_us = after.cpu_us.saturating_sub(before.cpu_us);
                let pct = cpu_us as f64 / (wall.as_secs_f64() * 1e6).max(1.0) * 100.0;
                let d = after.rss as i64 - before.rss as i64;
                let sign = if d >= 0 { "+" } else { "-" };
                if cpu_us < 1000 {
                    msg.push_str("  cpu <1ms");
                } else {
                    let _ = write!(msg, "  cpu {}ms ({pct:.0}%)", cpu_us / 1000);
                }
                let _ = write!(msg, "  mem {} ({sign}{})", mb(after.rss), mb(d.unsigned_abs()));
            }
            // A successful response came from the app, but it overlapped others.
            None if self.status < 400 && self.measures() => msg.push_str("  cpu/mem n/a (overlapped other requests)"),
            None => {}
        }
        if !self.note.is_empty() {
            let _ = write!(msg, "  ({})", self.note);
        }
        log(Event::Req, app, msg);
    }
}
