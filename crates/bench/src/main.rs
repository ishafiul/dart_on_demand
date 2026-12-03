//! dod-bench: benchmarks the node (the on-demand runtime) with real apps.
//!
//!   dod-bench build                 compile the fixtures to bench/build/
//!   dod-bench frameworks            cold start, req/s and latency per framework
//!   dod-bench apps                  how many apps one node serves at once
//!
//! Every run writes bench/results/<date>-<command>-<commit>/ with summary.md,
//! results.json and the node's logs.

mod load;
mod node;
mod sample;

use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

use clap::{Args, Parser, Subcommand};
use serde::Serialize;

use load::{Latency, LoadResult, Plan, Target};
use node::{Framework, Node, NodeOpts, Workload};
use sample::{Probe, Sampler, Usage};

#[derive(Parser)]
#[command(name = "dod-bench", about = "Benchmark the Dart on Demand node with real apps")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Compile the fixtures (bench/fixtures/*, Serverpod from examples/) to bench/build/.
    Build {
        #[arg(long, value_delimiter = ',', default_values = ["rust_http", "relic", "shelf", "serverpod"])]
        frameworks: Vec<Framework>,
    },
    /// Cold start, requests a second and latency of one app, per framework.
    Frameworks(FrameworksArgs),
    /// How many apps one node serves at once: N copies of an app, all under load, N growing.
    Apps(AppsArgs),
}

#[derive(Args, Clone)]
struct NodeArgs {
    /// The node's port.
    #[arg(long, default_value_t = 18080)]
    port: u16,
    /// The node's request log (RUNTIME_REQ_LOG): all, errors or off. `all` is the default in production.
    #[arg(long, default_value = "all")]
    req_log: String,
    /// The apps' sandbox (RUNTIME_SANDBOX): auto, required or none.
    /// `required` refuses to run without one (bubblewrap on Linux).
    #[arg(long, default_value = "auto")]
    sandbox: String,
    /// Most copies of one busy app (RUNTIME_MAX_COPIES). Default: the node's own (half the cores).
    #[arg(long)]
    max_copies: Option<usize>,
    /// Memory all apps may use together (RUNTIME_APPS_MEMORY), e.g. 2GB or 50%. Default: the node's own (75%).
    #[arg(long)]
    apps_memory: Option<String>,
    /// Threads for the load generator. It runs on the same machine, so it takes CPU from the node.
    #[arg(long, default_value_t = default_load_threads())]
    load_threads: usize,
    /// Where results go. Default: bench/results/<date>-<command>-<commit>/.
    #[arg(long)]
    out: Option<PathBuf>,
}

#[derive(Args)]
struct FrameworksArgs {
    #[command(flatten)]
    node: NodeArgs,
    #[arg(long, value_delimiter = ',', default_values = ["rust_http", "relic", "shelf", "serverpod"])]
    frameworks: Vec<Framework>,
    #[arg(long, value_delimiter = ',', default_values = ["plaintext", "json"])]
    workloads: Vec<Workload>,
    /// Open connections, each sending its next request when the last one answered.
    #[arg(long, default_value_t = 64)]
    connections: usize,
    /// Measured seconds per workload.
    #[arg(long, default_value_t = 10)]
    duration: u64,
    /// Seconds of load before measuring (wakes the app and lets extra copies start).
    #[arg(long, default_value_t = 3)]
    warmup: u64,
    /// Cold starts to time per framework (each a new app that never ran).
    #[arg(long, default_value_t = 10)]
    cold_starts: usize,
}

#[derive(Args)]
struct AppsArgs {
    #[command(flatten)]
    node: NodeArgs,
    #[arg(long, value_delimiter = ',', default_values = ["rust_http"])]
    frameworks: Vec<Framework>,
    /// Numbers of apps to try, in order. Apps stay running from one step to the next.
    #[arg(long, value_delimiter = ',', default_values_t = vec![10, 50, 100, 250, 500, 750, 1000])]
    steps: Vec<usize>,
    #[arg(long, default_value = "plaintext")]
    workload: Workload,
    /// New apps woken at the same time at the start of each step. A node's
    /// accept queue is 128 connections on macOS, so a burst much larger than
    /// that measures the OS more than the node.
    #[arg(long, default_value_t = 32)]
    wake_concurrency: usize,
    /// Connections: at least one per app, and at least this many.
    #[arg(long, default_value_t = 64)]
    connections: usize,
    /// Measured seconds per step.
    #[arg(long, default_value_t = 10)]
    duration: u64,
    /// Seconds of load before measuring.
    #[arg(long, default_value_t = 3)]
    warmup: u64,
    /// Keep the node running this many seconds after a failed step, to look
    /// at it (its port, pid and folder are printed).
    #[arg(long, default_value_t = 0)]
    hold_on_failure: u64,
    /// Seconds an app may idle before the node stops it (RUNTIME_IDLE_TIMEOUT).
    /// Waking a big step's new apps can take longer than the node's 20 s, and
    /// apps from earlier steps would stop meanwhile; this keeps them running.
    #[arg(long, default_value_t = 300.0)]
    idle_timeout: f64,
    /// Stop when more than this share of requests fail (errors, 503 or other
    /// statuses), or of new apps fail to wake.
    #[arg(long, default_value_t = 0.01)]
    max_error_rate: f64,
    /// Stop when p99 latency goes over this many milliseconds.
    #[arg(long, default_value_t = 1000.0)]
    max_p99_ms: f64,
}

fn default_load_threads() -> usize {
    let n = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    (n / 4).max(2)
}

impl NodeArgs {
    fn opts(&self) -> NodeOpts {
        NodeOpts {
            port: self.port,
            req_log: self.req_log.clone(),
            sandbox: self.sandbox.clone(),
            max_copies: self.max_copies,
            apps_memory: self.apps_memory.clone(),
            idle_timeout: None,
        }
    }
}

// ---- results ----

#[derive(Serialize)]
struct Metadata {
    command: String,
    commit: String,
    dirty: bool,
    date: String,
    os: String,
    cpus: usize,
    memory_gb: f64,
    load_threads: usize,
    req_log: String,
    sandbox: String,
    max_copies: Option<usize>,
    apps_memory: Option<String>,
}

#[derive(Serialize)]
struct ColdStart {
    framework: Framework,
    samples: usize,
    failed: usize,
    latency: Latency,
    /// Memory of one running app that answered one request.
    idle_app_rss_mb: f64,
}

#[derive(Serialize)]
struct FrameworkRun {
    framework: Framework,
    workload: Workload,
    path: String,
    connections: usize,
    load: LoadResult,
    usage: Usage,
}

#[derive(Serialize)]
struct AppsStep {
    framework: Framework,
    apps: usize,
    connections: usize,
    /// The apps new in this step, all woken at once.
    woken: usize,
    wake_failed: usize,
    wake: Latency,
    load: LoadResult,
    usage: Usage,
}

#[derive(Serialize)]
struct AppsLimit {
    framework: Framework,
    /// The most apps that passed.
    passed: usize,
    /// Why it stopped, if it did.
    stopped: Option<String>,
}

fn sh(cmd: &str, args: &[&str]) -> String {
    Command::new(cmd)
        .args(args)
        .current_dir(node::repo())
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}

fn metadata(command: &str, a: &NodeArgs) -> Metadata {
    let mut sys = sysinfo::System::new();
    sys.refresh_memory();
    let os = if cfg!(target_os = "macos") {
        format!("macOS {} ({})", sh("sw_vers", &["-productVersion"]), sh("uname", &["-m"]))
    } else {
        sh("uname", &["-srm"])
    };
    Metadata {
        command: command.into(),
        commit: sh("git", &["rev-parse", "--short", "HEAD"]),
        dirty: !sh("git", &["status", "--porcelain", "--untracked-files=no"]).is_empty(),
        date: sh("date", &["+%Y-%m-%d %H:%M:%S %z"]),
        os,
        cpus: std::thread::available_parallelism().map(|n| n.get()).unwrap_or(0),
        memory_gb: sys.total_memory() as f64 / 1e9,
        load_threads: a.load_threads,
        req_log: a.req_log.clone(),
        sandbox: a.sandbox.clone(),
        max_copies: a.max_copies,
        apps_memory: a.apps_memory.clone(),
    }
}

fn out_dir(command: &str, a: &NodeArgs) -> Result<PathBuf, String> {
    let dir = a.out.clone().unwrap_or_else(|| {
        let date = sh("date", &["+%Y-%m-%d-%H%M%S"]);
        let commit = sh("git", &["rev-parse", "--short", "HEAD"]);
        node::repo().join("bench/results").join(format!("{date}-{command}-{commit}"))
    });
    fs::create_dir_all(dir.join("logs")).map_err(|e| format!("{}: {e}", dir.display()))?;
    Ok(dir)
}

fn write_json(dir: &std::path::Path, value: &serde_json::Value) {
    let _ = fs::write(dir.join("results.json"), serde_json::to_string_pretty(value).unwrap_or_default());
}

/// Lets the load generator and node keep more sockets than the shell's default allows.
fn raise_open_files() {
    unsafe {
        let mut lim = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
        if libc::getrlimit(libc::RLIMIT_NOFILE, &mut lim) == 0 {
            let want = lim.rlim_max.min(61_440);
            if lim.rlim_cur < want {
                lim.rlim_cur = want;
                libc::setrlimit(libc::RLIMIT_NOFILE, &lim);
            }
        }
    }
}

fn check_built(frameworks: &[Framework]) -> Result<(), String> {
    let missing: Vec<&str> = frameworks.iter().filter(|f| !f.aot().exists()).map(|f| f.name()).collect();
    if missing.is_empty() {
        Ok(())
    } else {
        Err(format!("not built: {}. Run `dod-bench build` first", missing.join(", ")))
    }
}

fn fmt_ms(ms: f64) -> String {
    if ms >= 100.0 {
        format!("{ms:.0} ms")
    } else if ms >= 10.0 {
        format!("{ms:.1} ms")
    } else {
        format!("{ms:.2} ms")
    }
}

fn fmt_int(n: f64) -> String {
    let s = format!("{:.0}", n);
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn header(md: &mut String, title: &str, m: &Metadata) {
    let _ = writeln!(md, "# {title}\n");
    let _ = writeln!(
        md,
        "{} · {} CPUs · {:.0} GB · commit `{}`{} · {}\n",
        m.os,
        m.cpus,
        m.memory_gb,
        m.commit,
        if m.dirty { " (uncommitted changes)" } else { "" },
        m.date
    );
    let _ = writeln!(
        md,
        "The load generator runs on the same machine ({} threads), so it competes with the node for CPU. \
         Request log: `{}`. Sandbox: `{}`. Max copies per app: {}. Apps memory budget: {}.\n",
        m.load_threads,
        m.req_log,
        m.sandbox,
        m.max_copies.map_or("node default (half the cores)".into(), |n| n.to_string()),
        m.apps_memory.clone().unwrap_or_else(|| "node default (75% of RAM)".into()),
    );
}

// ---- frameworks ----

fn frameworks(a: &FrameworksArgs) -> Result<(), String> {
    check_built(&a.frameworks)?;
    let dir = out_dir("frameworks", &a.node)?;
    let meta = metadata("frameworks", &a.node);
    let mut colds = Vec::new();
    let mut runs = Vec::new();

    for &fw in &a.frameworks {
        eprintln!("\n== {} ==", fw.name());

        // Cold starts on their own node, so their apps don't sit in the load test.
        if a.cold_starts > 0 {
            let node = Node::start(&a.node.opts())?;
            let path = fw.path(Workload::Plaintext);
            // One first, not timed: loads the snapshot into the page cache.
            node.add_app("first", fw)?;
            let first = load::burst(node.addr, &[Target { app: "first".into(), path: path.into() }], 1, 1, Duration::from_secs(30));
            if let Some(Err(e)) = first.first() {
                let tail = node.log_tail(30);
                node.stop();
                return Err(format!("{} did not answer: {e}\n{tail}", fw.name()));
            }
            let mut res = Vec::new();
            for i in 0..a.cold_starts {
                let app = format!("cold{i}");
                node.add_app(&app, fw)?;
                res.extend(load::burst(node.addr, &[Target { app, path: path.into() }], 1, 1, Duration::from_secs(30)));
            }
            std::thread::sleep(Duration::from_millis(500));
            let snap = Probe::new(node.pid).snapshot();
            let idle = if snap.apps > 0 { snap.apps_rss as f64 / snap.apps as f64 / 1048576.0 } else { 0.0 };
            let (ok, failed, latency, errs) = load::summarize_burst(&res);
            eprintln!(
                "cold start  p50 {}  max {}  ({ok} ok, {failed} failed)  idle app {idle:.1} MB",
                fmt_ms(latency.p50),
                fmt_ms(latency.max)
            );
            for e in errs {
                eprintln!("  {e}");
            }
            colds.push(ColdStart { framework: fw, samples: ok + failed, failed, latency, idle_app_rss_mb: idle });
            node.save_log(&dir.join(format!("logs/{}-cold.log", fw.name())));
            node.stop();
        }

        let node = Node::start(&a.node.opts())?;
        node.add_app("app", fw)?;
        for &w in &a.workloads {
            let path = fw.path(w).to_string();
            let plan = Plan {
                addr: node.addr,
                targets: vec![Target { app: "app".into(), path: path.clone() }; a.connections],
                warmup: Duration::from_secs(a.warmup),
                duration: Duration::from_secs(a.duration),
                threads: a.node.load_threads,
                timeout: Duration::from_secs(30),
            };
            let sampler = Sampler::start(node.pid, plan.warmup, Duration::from_millis(500));
            let load = load::run(&plan);
            let usage = sampler.finish();
            eprintln!(
                "{:<9}  {:>9} req/s  p50 {}  p99 {}  failed {}  copies {}  node {:.0}% CPU {:.0} MB  apps {:.0}% CPU {:.0} MB",
                w.name(),
                fmt_int(load.rps),
                fmt_ms(load.latency.p50),
                fmt_ms(load.latency.p99),
                load.failed(),
                usage.app_processes,
                usage.node_cpu_pct,
                usage.node_rss_mb,
                usage.apps_cpu_pct,
                usage.apps_rss_mb
            );
            runs.push(FrameworkRun { framework: fw, workload: w, path, connections: a.connections, load, usage });
        }
        node.save_log(&dir.join(format!("logs/{}.log", fw.name())));
        node.stop();
    }

    let mut md = String::new();
    header(&mut md, "Frameworks on the node", &meta);
    let _ = writeln!(
        md,
        "One app per framework behind the node, {} connections, {} s warm-up then {} s measured per workload. \
         Every framework serves the same bodies; Serverpod has no plain routes on its API server, so `plaintext` \
         is its health check (`GET /`) and `json` its generated `greeting/hello` endpoint.\n",
        a.connections, a.warmup, a.duration
    );
    let _ = writeln!(md, "## Requests a second\n");
    let _ = writeln!(md, "| Framework | Workload | req/s | p50 | p90 | p99 | max | failed | copies | node CPU | node RSS | apps CPU | apps RSS |");
    let _ = writeln!(md, "|---|---|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|");
    for r in &runs {
        let _ = writeln!(
            md,
            "| {} | {} | {} | {} | {} | {} | {} | {} | {} | {:.0}% | {:.0} MB | {:.0}% | {:.0} MB |",
            r.framework.name(),
            r.workload.name(),
            fmt_int(r.load.rps),
            fmt_ms(r.load.latency.p50),
            fmt_ms(r.load.latency.p90),
            fmt_ms(r.load.latency.p99),
            fmt_ms(r.load.latency.max),
            r.load.failed(),
            r.usage.app_processes,
            r.usage.node_cpu_pct,
            r.usage.node_rss_mb,
            r.usage.apps_cpu_pct,
            r.usage.apps_rss_mb
        );
    }
    if !colds.is_empty() {
        let _ = writeln!(md, "\n## Cold start\n");
        let _ = writeln!(md, "Time from the request to the answer for an app that wasn't running, each a new app, one at a time.\n");
        let _ = writeln!(md, "| Framework | samples | p50 | p90 | max | failed | one idle app |");
        let _ = writeln!(md, "|---|--:|--:|--:|--:|--:|--:|");
        for c in &colds {
            let _ = writeln!(
                md,
                "| {} | {} | {} | {} | {} | {} | {:.1} MB |",
                c.framework.name(),
                c.samples,
                fmt_ms(c.latency.p50),
                fmt_ms(c.latency.p90),
                fmt_ms(c.latency.max),
                c.failed,
                c.idle_app_rss_mb
            );
        }
    }
    let _ = writeln!(md, "\nCPU is per core (100% = one core), averaged over the measured window; RSS is the peak. `copies` is the most app processes seen.");
    fs::write(dir.join("summary.md"), &md).map_err(|e| e.to_string())?;
    write_json(&dir, &serde_json::json!({ "metadata": meta, "runs": runs, "cold_starts": colds }));
    println!("{md}");
    eprintln!("results in {}", dir.display());
    Ok(())
}

// ---- apps ----

fn apps(a: &AppsArgs) -> Result<(), String> {
    check_built(&a.frameworks)?;
    let dir = out_dir("apps", &a.node)?;
    let meta = metadata("apps", &a.node);
    let mut steps = Vec::new();
    let mut limits = Vec::new();
    let mut want = a.steps.clone();
    want.sort_unstable();
    want.dedup();

    for &fw in &a.frameworks {
        eprintln!("\n== {} ==", fw.name());
        let node = Node::start(&NodeOpts { idle_timeout: Some(a.idle_timeout), ..a.node.opts() })?;
        let path = fw.path(a.workload).to_string();
        let mut have = 0;
        let mut passed = 0;
        let mut stopped = None;
        for &n in &want {
            for i in have..n {
                node.add_app(&format!("a{i:05}"), fw)?;
            }
            let fresh: Vec<Target> = (have..n).map(|i| Target { app: format!("a{i:05}"), path: path.clone() }).collect();
            let woke = load::burst(node.addr, &fresh, a.wake_concurrency, a.node.load_threads, Duration::from_secs(30));
            let (_, wake_failed, wake, errs) = load::summarize_burst(&woke);
            have = n;

            let connections = a.connections.max(n);
            let plan = Plan {
                addr: node.addr,
                targets: (0..connections).map(|c| Target { app: format!("a{:05}", c % n), path: path.clone() }).collect(),
                warmup: Duration::from_secs(a.warmup),
                duration: Duration::from_secs(a.duration),
                threads: a.node.load_threads,
                timeout: Duration::from_secs(30),
            };
            let sampler = Sampler::start(node.pid, plan.warmup, Duration::from_millis(500));
            let load = load::run(&plan);
            let usage = sampler.finish();
            eprintln!(
                "{n:>5} apps  wake {} new: p50 {} max {} ({wake_failed} failed)  |  {:>9} req/s  p99 {}  failed {}  running {}  apps {:.0} MB  node {:.0} MB {:.0}% CPU",
                fresh.len(),
                fmt_ms(wake.p50),
                fmt_ms(wake.max),
                fmt_int(load.rps),
                fmt_ms(load.latency.p99),
                load.failed(),
                usage.app_processes,
                usage.apps_rss_mb,
                usage.node_rss_mb,
                usage.node_cpu_pct
            );
            for e in &errs {
                eprintln!("  {e}");
            }
            let reason = if wake_failed as f64 > fresh.len() as f64 * a.max_error_rate {
                Some(format!("{wake_failed} of {} new apps failed to wake", fresh.len()))
            } else if load.apps_without_ok > 0 {
                Some(format!("{} apps never answered under load", load.apps_without_ok))
            } else if load.error_rate() > a.max_error_rate {
                Some(format!("{:.1}% of requests failed", load.error_rate() * 100.0))
            } else if load.latency.p99 > a.max_p99_ms {
                Some(format!("p99 {} is over {}", fmt_ms(load.latency.p99), fmt_ms(a.max_p99_ms)))
            } else {
                None
            };
            steps.push(AppsStep { framework: fw, apps: n, connections, woken: fresh.len(), wake_failed, wake, load, usage });
            if reason.is_some() {
                stopped = reason;
                break;
            }
            passed = n;
        }
        if let Some(r) = &stopped {
            eprintln!("stopped: {r}");
            if a.hold_on_failure > 0 {
                eprintln!("holding the node {} s: pid {}, {}", a.hold_on_failure, node.pid, node.addr);
                std::thread::sleep(Duration::from_secs(a.hold_on_failure));
            }
        }
        limits.push(AppsLimit { framework: fw, passed, stopped });
        node.save_log(&dir.join(format!("logs/{}.log", fw.name())));
        node.stop();
    }

    let mut md = String::new();
    header(&mut md, "How many apps one node serves", &meta);
    let _ = writeln!(
        md,
        "N copies of the same app, every one under load at once: at least one connection per app ({} minimum), \
         `{}` workload, {} s warm-up then {} s measured per step. Apps stay running from one step to the next; \
         each step first wakes its new apps, {} at a time. Idle timeout {} s, so apps from earlier steps keep running. A step fails when an app never answers under load, \
         over {:.1}% of new apps fail to wake or of requests fail, or p99 goes over {}.\n",
        a.connections,
        a.workload.name(),
        a.warmup,
        a.duration,
        a.wake_concurrency,
        a.idle_timeout,
        a.max_error_rate * 100.0,
        fmt_ms(a.max_p99_ms)
    );
    let _ = writeln!(md, "## Result\n");
    for l in &limits {
        let _ = writeln!(
            md,
            "- **{}**: {} apps at once{}",
            l.framework.name(),
            l.passed,
            l.stopped.as_ref().map_or(" (every step passed)".into(), |r| format!("; the next step failed: {r}"))
        );
    }
    let _ = writeln!(md, "\n## Steps\n");
    let _ = writeln!(md, "| Framework | apps | new apps woken | wake p50 | wake max | req/s | req/s per app | p50 | p99 | failed | running | apps RSS | per app | node RSS | node CPU | apps CPU |");
    let _ = writeln!(md, "|---|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|");
    for s in &steps {
        let per_app = if s.usage.app_processes > 0 { s.usage.apps_rss_mb / s.usage.app_processes as f64 } else { 0.0 };
        let _ = writeln!(
            md,
            "| {} | {} | {}{} | {} | {} | {} | {:.0} | {} | {} | {} | {} | {:.0} MB | {:.1} MB | {:.0} MB | {:.0}% | {:.0}% |",
            s.framework.name(),
            s.apps,
            s.woken,
            if s.wake_failed > 0 { format!(" ({} failed)", s.wake_failed) } else { String::new() },
            fmt_ms(s.wake.p50),
            fmt_ms(s.wake.max),
            fmt_int(s.load.rps),
            s.load.rps / s.apps as f64,
            fmt_ms(s.load.latency.p50),
            fmt_ms(s.load.latency.p99),
            s.load.failed(),
            s.usage.app_processes,
            s.usage.apps_rss_mb,
            per_app,
            s.usage.node_rss_mb,
            s.usage.node_cpu_pct,
            s.usage.apps_cpu_pct
        );
    }
    let _ = writeln!(
        md,
        "\n`running` is the most app processes seen (extra copies of busy apps included). RSS counts pages the apps \
         share once per app, so the apps' real total is lower. CPU is per core (100% = one core), averaged over the \
         measured window. Apps that are asleep use no memory, so a node can hold far more apps than it runs at once: \
         this measures the apps it runs at once."
    );
    fs::write(dir.join("summary.md"), &md).map_err(|e| e.to_string())?;
    write_json(&dir, &serde_json::json!({ "metadata": meta, "steps": steps, "limits": limits }));
    println!("{md}");
    eprintln!("results in {}", dir.display());
    Ok(())
}

fn main() {
    let cli = Cli::parse();
    raise_open_files();
    let res = match &cli.cmd {
        Cmd::Build { frameworks } => frameworks.iter().try_for_each(|f| {
            eprintln!("== {} ==", f.name());
            f.build()
        }),
        Cmd::Frameworks(a) => frameworks(a),
        Cmd::Apps(a) => apps(a),
    };
    if let Err(e) = res {
        eprintln!("dod-bench: {e}");
        std::process::exit(1);
    }
}
