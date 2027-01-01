//! One `req` line per request: after the response body has been fully sent,
//! or right away for errors. For a request that ran alone in its process, it
//! also shows that process's CPU time and memory change.

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Instant;

use store::settings::RequestRules;

use crate::apps::App;
use crate::config::ReqLogLevel;
use crate::telemetry::format::{mb, ms};
use crate::telemetry::log::{log, paint, Event};
use crate::telemetry::procstat::{sample, Usage};
use crate::telemetry::recent::{mask, mask_headers};

pub struct ReqLog {
    pub level: ReqLogLevel,
    pub t0: Instant,
    pub method: hyper::Method,
    pub path: Option<hyper::http::uri::PathAndQuery>,
    pub status: u16,
    pub note: String,
    /// Set when the request started alone in its process (and is measured).
    pub proc: Option<Measured>,
    /// The app exists (requests for unknown names aren't summed up or kept).
    known: bool,
    /// Who sent it.
    pub(super) client: Option<std::net::IpAddr>,
    /// What its settings let the log keep.
    pub(super) rules: Arc<RequestRules>,
    /// It started the app.
    pub cold: bool,
    /// Another node answered it, and logs and counts it.
    pub elsewhere: bool,
    /// What the request log keeps for every request, like Cloudflare's
    /// default HTTP request fields (no headers, no cookies).
    pub info: Info,
    /// Response body bytes sent, counted as they stream out.
    pub response_bytes: u64,
    pub content_type: Option<String>,
    /// Request and response headers, only while someone watches live logs.
    pub headers: Option<Box<Headers>>,
}

pub struct Info {
    pub client_ip: Option<String>,
    pub http_version: String,
    pub host: Option<String>,
    pub user_agent: Option<String>,
    pub referer: Option<String>,
    /// From `cf-ipcountry`, when Cloudflare is in front.
    pub country: Option<String>,
    /// From `content-length`.
    pub request_bytes: Option<u64>,
}

pub struct Headers {
    pub request: Vec<[String; 2]>,
    pub response: Vec<[String; 2]>,
}

/// A header's value as text, cut to `max` bytes.
fn header<B>(req: &hyper::Request<B>, name: &str, max: usize) -> Option<String> {
    let v = req.headers().get(name)?.to_str().ok()?;
    let mut cut = v.len().min(max);
    while !v.is_char_boundary(cut) {
        cut -= 1;
    }
    Some(v[..cut].to_string())
}

/// An ID for a request (or a minute of them), unique on this node and unlikely
/// to repeat across nodes. The deploy service keeps each only once, however
/// often a node sends it.
pub fn unique_id() -> String {
    static SALT: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let salt = SALT.get_or_init(|| {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        (t.as_nanos() as u32) ^ std::process::id().rotate_left(16)
    });
    format!("{salt:08x}{:08x}", SEQ.fetch_add(1, Ordering::Relaxed) as u32)
}

pub struct Measured {
    pub app: Arc<App>,
    pub pid: u32,
    pub before: Usage,
    /// The app's `started_reqs` after this request entered.
    pub seq: u64,
}

impl ReqLog {
    pub fn new<B>(level: ReqLogLevel, req: &hyper::Request<B>, client: Option<std::net::IpAddr>) -> ReqLog {
        // Copying headers costs, so only while someone watches some app.
        let headers = crate::telemetry::recent::any_watched().then(|| {
            Box::new(Headers { request: crate::telemetry::recent::headers(req.headers()), response: Vec::new() })
        });
        let info = Info {
            client_ip: client.map(|ip| ip.to_string()),
            http_version: format!("{:?}", req.version()),
            host: header(req, "host", 200),
            user_agent: header(req, "user-agent", 300),
            // Masked before it's cut: a name cut off would hide what follows.
            referer: header(req, "referer", 8192).map(|r| {
                let mut r = crate::telemetry::recent::mask_query(&r).into_owned();
                crate::telemetry::recent::cut(&mut r, 300);
                r
            }),
            country: header(req, "cf-ipcountry", 8),
            request_bytes: header(req, "content-length", 20).and_then(|v| v.parse().ok()),
        };
        ReqLog {
            level,
            t0: Instant::now(),
            method: req.method().clone(),
            path: req.uri().path_and_query().cloned(),
            status: 0,
            note: String::new(),
            proc: None,
            known: false,
            client,
            rules: Default::default(),
            cold: false,
            elsewhere: false,
            info,
            response_bytes: 0,
            content_type: None,
            headers,
        }
    }

    /// The request is for an app that exists, with these settings.
    pub fn known(&mut self, rules: Arc<RequestRules>) {
        self.known = true;
        if let Some(r) = &mut self.info.referer {
            *r = mask(r, &rules.log).into_owned();
        }
        self.rules = rules;
    }

    /// Should requests be measured (sampled) at all?
    pub fn measures(&self) -> bool {
        self.level == ReqLogLevel::All
    }

    pub fn write(&self, app: &str) {
        if self.elsewhere {
            return;
        }
        let to_terminal = match self.level {
            ReqLogLevel::Off => false,
            ReqLogLevel::Errors => self.status >= 400,
            ReqLogLevel::All => true,
        } && self.rules.log.requests;
        use std::fmt::Write;
        let wall = self.t0.elapsed();
        let path = self.path.as_ref().map(|p| p.as_str()).unwrap_or("/");
        let path = &*mask(path, &self.rules.log);
        let measured = self.proc.as_ref().and_then(|p| {
            let alone = p.app.counters.started_reqs.load(Ordering::SeqCst) == p.seq && p.app.in_flight() <= 1;
            alone.then(|| sample(p.pid).map(|after| (p.before, after))).flatten()
        });
        let cpu_us = measured.map(|(before, after)| after.cpu_us.saturating_sub(before.cpu_us));
        if self.known {
            let micros = wall.as_micros() as u64;
            crate::telemetry::minutes::record(app, self.rules.log.requests.then_some(path), self.status, micros, self.cold, cpu_us);
        }
        let watched = crate::telemetry::recent::watched(app);
        if self.known && self.rules.log.requests {
            let r = crate::telemetry::recent::Request {
                id: unique_id(),
                app: app.to_string(),
                seq: 0,
                at: crate::telemetry::recent::now_ms(),
                method: self.method.as_str().chars().take(32).collect(),
                path: path.to_string(),
                status: self.status,
                micros: wall.as_micros() as u64,
                cpu_micros: cpu_us,
                mem_bytes: measured.map(|(_, after)| after.rss),
                note: self.note.clone(),
                client_ip: self.info.client_ip.clone(),
                http_version: Some(self.info.http_version.clone()),
                host: self.info.host.clone(),
                user_agent: self.info.user_agent.clone(),
                referer: self.info.referer.clone(),
                country: self.info.country.clone(),
                request_bytes: self.info.request_bytes,
                response_bytes: self.response_bytes,
                content_type: self.content_type.clone(),
                request_headers: Vec::new(),
                response_headers: Vec::new(),
            };
            // Live logs, with headers, only for apps someone watches.
            if watched {
                let mut live = r.clone();
                if let Some(h) = &self.headers {
                    (live.request_headers, live.response_headers) = (h.request.clone(), h.response.clone());
                    mask_headers(&mut live.request_headers, &self.rules.log);
                    mask_headers(&mut live.response_headers, &self.rules.log);
                }
                crate::telemetry::recent::record(app, live);
            }
            // The request log keeps every request, without headers.
            crate::telemetry::history::push(r);
        }
        if !to_terminal {
            return;
        }
        let mut msg = String::with_capacity(96);
        if self.status >= 400 {
            msg.push_str(&paint("31", &self.status.to_string()));
        } else {
            let _ = write!(msg, "{}", self.status);
        }
        let _ = write!(msg, "  {} {path}  {}", self.method, ms(wall));
        match (measured, cpu_us) {
            (Some((before, after)), Some(cpu_us)) => {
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
            _ if self.status < 400 && self.measures() => msg.push_str("  cpu/mem n/a (overlapped other requests)"),
            _ => {}
        }
        if !self.note.is_empty() {
            let _ = write!(msg, "  ({})", self.note);
        }
        log(Event::Req, app, msg);
    }

}
