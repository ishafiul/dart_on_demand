//! The load generator: closed-loop HTTP/1.1 keep-alive connections, like oha,
//! but each connection is pinned to one app (`x-app` header), so one run can
//! spread traffic over hundreds of apps.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

use bytes::Bytes;
use http_body_util::{BodyExt, Empty};
use hyper::client::conn::http1::SendRequest;
use hyper::Request;
use hyper_util::rt::TokioIo;
use serde::Serialize;
use tokio::net::TcpStream;

/// What one connection asks for.
#[derive(Clone)]
pub struct Target {
    pub app: String,
    pub path: String,
}

pub struct Plan {
    pub addr: SocketAddr,
    /// One entry per connection.
    pub targets: Vec<Target>,
    pub warmup: Duration,
    pub duration: Duration,
    pub threads: usize,
    pub timeout: Duration,
}

/// Latency percentiles in milliseconds.
#[derive(Serialize, Clone, Default)]
pub struct Latency {
    pub p50: f64,
    pub p90: f64,
    pub p99: f64,
    pub max: f64,
}

impl Latency {
    pub fn of(mut us: Vec<u32>) -> Latency {
        if us.is_empty() {
            return Latency::default();
        }
        us.sort_unstable();
        let at = |q: f64| us[((us.len() - 1) as f64 * q).round() as usize] as f64 / 1000.0;
        Latency { p50: at(0.50), p90: at(0.90), p99: at(0.99), max: at(1.0) }
    }
}

#[derive(Serialize, Clone, Default)]
pub struct LoadResult {
    /// Responses that finished inside the measured window.
    pub requests: u64,
    pub rps: f64,
    pub ok: u64,
    /// 503: every copy of the app was at its in-flight limit.
    pub busy: u64,
    /// Any other status that isn't 200.
    pub other_status: u64,
    /// Connect errors, broken connections and timeouts.
    pub errors: u64,
    pub latency: Latency,
    /// Apps that never answered 200 during the whole run (warm-up included).
    pub apps_without_ok: usize,
}

impl LoadResult {
    pub fn failed(&self) -> u64 {
        self.busy + self.other_status + self.errors
    }

    pub fn error_rate(&self) -> f64 {
        let all = self.requests + self.errors;
        if all == 0 {
            return 1.0;
        }
        self.failed() as f64 / all as f64
    }
}

#[derive(Default)]
struct ConnStats {
    lat_us: Vec<u32>,
    ok: u64,
    busy: u64,
    other: u64,
    errors: u64,
    ever_ok: bool,
}

type Sender = SendRequest<Empty<Bytes>>;

async fn connect(addr: SocketAddr) -> Result<Sender, String> {
    let tcp = TcpStream::connect(addr).await.map_err(|e| format!("connect: {e}"))?;
    let _ = tcp.set_nodelay(true);
    let (sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(tcp))
        .await
        .map_err(|e| format!("handshake: {e}"))?;
    tokio::spawn(async move {
        let _ = conn.await;
    });
    Ok(sender)
}

fn request(t: &Target) -> Request<Empty<Bytes>> {
    Request::get(&t.path)
        .header("host", format!("{}.localhost", t.app))
        .header("x-app", &t.app)
        .body(Empty::new())
        .expect("valid request")
}

/// Sends one request and reads the whole body: (status, time).
async fn send(sender: &mut Sender, t: &Target) -> Result<u16, String> {
    let resp = sender.send_request(request(t)).await.map_err(|e| e.to_string())?;
    let status = resp.status().as_u16();
    resp.into_body().collect().await.map_err(|e| e.to_string())?;
    Ok(status)
}

async fn run_conn(addr: SocketAddr, t: Target, measure_from: Instant, end: Instant, timeout: Duration) -> ConnStats {
    let mut st = ConnStats::default();
    let mut sender: Option<Sender> = None;
    // A request still running at `end` gets this much longer before we give up on it.
    let hard_end = end + Duration::from_secs(5);
    while Instant::now() < end {
        if sender.is_none() {
            match connect(addr).await {
                Ok(s) => sender = Some(s),
                Err(_) => {
                    if Instant::now() >= measure_from {
                        st.errors += 1;
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                    continue;
                }
            }
        }
        let s = sender.as_mut().unwrap();
        let t0 = Instant::now();
        let limit = timeout.min(hard_end.saturating_duration_since(t0));
        let res = tokio::time::timeout(limit, send(s, &t)).await;
        let t1 = Instant::now();
        let measured = t0 >= measure_from && t1 <= end;
        match res {
            Ok(Ok(status)) => {
                st.ever_ok |= status == 200;
                if measured {
                    st.lat_us.push((t1 - t0).as_micros().min(u32::MAX as u128) as u32);
                    match status {
                        200 => st.ok += 1,
                        503 => st.busy += 1,
                        _ => st.other += 1,
                    }
                }
            }
            Ok(Err(_)) | Err(_) => {
                // A request cut off by the end of the run isn't the node's fault.
                if t0 >= measure_from && t1 <= end {
                    st.errors += 1;
                }
                sender = None;
            }
        }
    }
    st
}

fn tokio_rt(threads: usize) -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(threads.max(1))
        .enable_all()
        .build()
        .expect("tokio runtime")
}

/// Runs the plan: warm-up, then the measured window.
pub fn run(plan: &Plan) -> LoadResult {
    let rt = tokio_rt(plan.threads);
    let start = Instant::now();
    let measure_from = start + plan.warmup;
    let end = measure_from + plan.duration;
    let stats: Vec<(String, ConnStats)> = rt.block_on(async {
        let handles: Vec<_> = plan
            .targets
            .iter()
            .cloned()
            .map(|t| {
                let app = t.app.clone();
                (app, tokio::spawn(run_conn(plan.addr, t, measure_from, end, plan.timeout)))
            })
            .collect();
        let mut out = Vec::with_capacity(handles.len());
        for (app, h) in handles {
            out.push((app, h.await.unwrap_or_default()));
        }
        out
    });
    rt.shutdown_background();

    let mut r = LoadResult::default();
    let mut ever_ok: HashMap<&str, bool> = HashMap::new();
    let mut lat = Vec::new();
    for (app, s) in &stats {
        r.ok += s.ok;
        r.busy += s.busy;
        r.other_status += s.other;
        r.errors += s.errors;
        *ever_ok.entry(app).or_default() |= s.ever_ok;
        lat.extend_from_slice(&s.lat_us);
    }
    r.requests = r.ok + r.busy + r.other_status;
    r.rps = r.requests as f64 / plan.duration.as_secs_f64();
    r.latency = Latency::of(lat);
    r.apps_without_ok = ever_ok.values().filter(|ok| !**ok).count();
    r
}

/// One request per target, each on a new connection, at most `concurrency`
/// at once: how long until each answered. Err for a failed or non-200 answer.
pub fn burst(
    addr: SocketAddr,
    targets: &[Target],
    concurrency: usize,
    threads: usize,
    timeout: Duration,
) -> Vec<Result<Duration, String>> {
    let rt = tokio_rt(threads);
    let gate = std::sync::Arc::new(tokio::sync::Semaphore::new(concurrency.max(1)));
    let out = rt.block_on(async {
        let handles: Vec<_> = targets
            .iter()
            .cloned()
            .map(|t| {
                let gate = gate.clone();
                tokio::spawn(async move {
                    let _permit = gate.acquire_owned().await;
                    let t0 = Instant::now();
                    let res = tokio::time::timeout(timeout, async {
                        let mut s = connect(addr).await?;
                        send(&mut s, &t).await
                    })
                    .await;
                    match res {
                        Ok(Ok(200)) => Ok(t0.elapsed()),
                        Ok(Ok(status)) => Err(format!("{}: status {status}", t.app)),
                        Ok(Err(e)) => Err(format!("{}: {e}", t.app)),
                        Err(_) => Err(format!("{}: no answer in {timeout:?}", t.app)),
                    }
                })
            })
            .collect();
        let mut out = Vec::with_capacity(handles.len());
        for h in handles {
            out.push(h.await.unwrap_or_else(|e| Err(e.to_string())));
        }
        out
    });
    rt.shutdown_background();
    out
}

/// Summary of a burst in milliseconds: (ok, failed, latency, first errors).
pub fn summarize_burst(results: &[Result<Duration, String>]) -> (usize, usize, Latency, Vec<String>) {
    let ok: Vec<u32> = results
        .iter()
        .filter_map(|r| r.as_ref().ok())
        .map(|d| d.as_micros().min(u32::MAX as u128) as u32)
        .collect();
    let errs: Vec<String> = results.iter().filter_map(|r| r.as_ref().err().cloned()).collect();
    let n_ok = ok.len();
    (n_ok, errs.len(), Latency::of(ok), errs.into_iter().take(5).collect())
}
