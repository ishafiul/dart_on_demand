//! `GET /metrics` for Prometheus, on an address of its own
//! (`RUNTIME_METRICS_LISTEN`): never on the one that serves apps, where every
//! path is an app's.

use std::collections::HashMap;
use std::convert::Infallible;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use http_body_util::Full;
use hyper::body::{Bytes, Incoming};
use hyper::service::service_fn;
use hyper::{header, Method, Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use store::metrics::{allowed, seconds, Page, CONTENT_TYPE};
use tokio::net::TcpListener;
use tokio::sync::Mutex;

use super::Node;
use crate::apps::app::Counters;
use crate::apps::App;
use crate::telemetry::log::{log, Event};
use crate::telemetry::{minutes, procstat};

/// CPU time of processes, by app: added up from one scrape to the next, so
/// it only grows, though processes come and go. What one used after its last
/// scrape isn't in it.
#[derive(Default)]
struct Cpu {
    /// pid -> what it had used.
    last: HashMap<u32, u64>,
    total: HashMap<String, u64>,
}

struct Metrics {
    node: Arc<Node>,
    started: Instant,
    cpu: Mutex<Cpu>,
}

pub async fn serve(node: Arc<Node>, listener: TcpListener) {
    let m = Arc::new(Metrics { node, started: Instant::now(), cpu: Default::default() });
    loop {
        let (stream, _) = match listener.accept().await {
            Ok(s) => s,
            Err(e) => {
                log(Event::Warn, "-", format!("metrics: {e}"));
                tokio::time::sleep(Duration::from_secs(1)).await;
                continue;
            }
        };
        let m = m.clone();
        tokio::spawn(async move {
            let answer = service_fn(move |req| {
                let m = m.clone();
                async move { Ok::<_, Infallible>(m.answer(req).await) }
            });
            let serve = hyper::server::conn::http1::Builder::new()
                .timer(TokioTimer::new())
                .header_read_timeout(Duration::from_secs(10))
                .keep_alive(false)
                .serve_connection(TokioIo::new(stream), answer);
            let _ = tokio::time::timeout(Duration::from_secs(30), serve).await;
        });
    }
}

fn plain(status: StatusCode, text: &'static str) -> Response<Full<Bytes>> {
    let mut r = Response::new(Full::new(Bytes::from_static(text.as_bytes())));
    *r.status_mut() = status;
    r
}

impl Metrics {
    async fn answer(&self, req: Request<Incoming>) -> Response<Full<Bytes>> {
        if req.uri().path() != "/metrics" || req.method() != Method::GET {
            return plain(StatusCode::NOT_FOUND, "GET /metrics\n");
        }
        let given = req.headers().get(header::AUTHORIZATION).and_then(|v| v.to_str().ok());
        if self.node.cfg.metrics_token.as_ref().is_some_and(|t| !allowed(given, t)) {
            return plain(StatusCode::UNAUTHORIZED, "needs Authorization: Bearer <RUNTIME_METRICS_TOKEN>\n");
        }
        let mut r = Response::new(Full::new(Bytes::from(self.page().await)));
        r.headers_mut().insert(header::CONTENT_TYPE, header::HeaderValue::from_static(CONTENT_TYPE));
        r
    }

    async fn page(&self) -> String {
        let node = &self.node;
        let mut p = Page::default();
        p.metric("dod_node_info", "gauge", "The node's version and platform.")
            .sample(&[("version", store::VERSION), ("target", &store::bucket::host_target())], 1);
        p.one("dod_node_uptime_seconds", "gauge", "Since the node started.", self.started.elapsed().as_secs());
        p.one("dod_node_paused", "gauge", "1 while an admin paused it.", u8::from(node.supervisor.paused.load(Ordering::SeqCst)));
        if let Some(u) = procstat::sample(std::process::id()) {
            p.one("dod_node_cpu_seconds_total", "counter", "CPU time of the node itself, without apps.", seconds(u.cpu_us));
            p.one("dod_node_memory_bytes", "gauge", "Memory of the node itself, without apps.", u.rss);
        }

        let mut apps = node.apps.all();
        apps.sort_by(|a, b| a.name().cmp(b.name()));
        let totals = minutes::totals();
        p.metric("dod_app_requests_total", "counter", "Requests answered, by class of status.");
        for a in &apps {
            let t = totals.get(a.name()).cloned().unwrap_or_default();
            for (class, n) in ["2xx", "3xx", "4xx", "5xx"].iter().zip(t.by_status) {
                p.sample(&[("app", a.name()), ("status", class)], n);
            }
        }
        p.metric("dod_app_request_duration_seconds", "histogram", "From a request's arrival to the end of its answer.");
        for a in &apps {
            if let Some(t) = totals.get(a.name()) {
                p.histogram(("app", a.name()), &minutes::BUCKETS_US, &t.latency, t.micros);
            }
        }

        type Counter = (&'static str, &'static str, fn(&Counters) -> &AtomicU64);
        let counters: [Counter; 6] = [
            ("dod_app_starts_total", "Times a process of it was started.", |c| &c.starts),
            ("dod_app_crashes_total", "Times it exited by itself.", |c| &c.crashes),
            ("dod_app_limit_kills_total", "Times it was stopped for going over a limit.", |c| &c.limit_kills),
            ("dod_app_early_stops_total", "Times it was stopped early to free memory for others.", |c| &c.early_stops),
            ("dod_app_refused_requests_total", "Requests answered 503 because every copy had all it takes at once.", |c| &c.shed),
            ("dod_app_websockets", "WebSockets it serves itself, open now.", |c| &c.ws_open),
        ];
        for (name, help, of) in counters {
            p.metric(name, if name.ends_with("_total") { "counter" } else { "gauge" }, help);
            for a in &apps {
                p.sample(&[("app", a.name())], of(&a.counters).load(Ordering::Relaxed));
            }
        }

        let mut gauge = |name: &'static str, help: &str, of: &dyn Fn(&App) -> u64| {
            p.metric(name, "gauge", help);
            for a in &apps {
                p.sample(&[("app", a.name())], of(a));
            }
        };
        gauge("dod_app_copies", "Its running processes; 0 while it sleeps.", &|a| a.instances().len() as u64);
        gauge("dod_app_requests_in_flight", "Requests it works on now.", &|a| a.in_flight() as u64);
        gauge("dod_app_crashing", "1 while it keeps crashing and waits before its next start.", &|a| {
            let up = a.instances().first().map(|i| i.started.elapsed());
            u64::from(a.crashed.lock().unwrap().report(Instant::now(), up).is_some())
        });
        let mut memory: HashMap<String, u64> = HashMap::new();
        let cpu = {
            let mut cpu = self.cpu.lock().await;
            let mut now = HashMap::new();
            for a in &apps {
                for i in a.instances() {
                    let Some(u) = procstat::sample(i.pid) else { continue };
                    let before = cpu.last.get(&i.pid).copied().filter(|b| *b <= u.cpu_us).unwrap_or(0);
                    *cpu.total.entry(a.name().to_string()).or_default() += u.cpu_us - before;
                    *memory.entry(a.name().to_string()).or_default() += u.rss;
                    now.insert(i.pid, u.cpu_us);
                }
            }
            cpu.last = now;
            cpu.total.retain(|app, _| apps.iter().any(|a| a.name() == app));
            cpu.total.clone()
        };
        gauge("dod_app_memory_bytes", "Memory of its processes.", &|a| memory.get(a.name()).copied().unwrap_or(0));
        // Reads the cells' counts from disk.
        let platform = &node.supervisor.platform;
        let (kv, names) = (platform.kv.clone(), apps.iter().map(|a| a.name().to_string()).collect::<Vec<_>>());
        let kept: HashMap<String, (u64, u64)> = tokio::task::spawn_blocking(move || {
            let month = crate::platform::kv::month(crate::platform::kv::now_ms());
            names.into_iter().map(|n| (n.clone(), (kv.known_writes(&n, &month, true), kv.stored(&n)))).collect()
        })
        .await
        .unwrap_or_default();
        gauge("dod_app_stored_bytes", "What its stores, durable objects and queues take on this node.", &|a| kept.get(a.name()).map_or(0, |k| k.1));
        gauge("dod_app_month_kv_writes", "KV and durable object writes this month (UTC).", &|a| kept.get(a.name()).map_or(0, |k| k.0));
        gauge("dod_app_month_queue_messages", "Queue messages sent this month (UTC).", &|a| platform.objects.queue_sent(a.name()));
        p.metric("dod_app_cpu_seconds_total", "counter", "CPU time of its processes.");
        for a in &apps {
            p.sample(&[("app", a.name())], seconds(cpu.get(a.name()).copied().unwrap_or(0)));
        }
        p.text()
    }
}
