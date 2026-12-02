//! The `stats` lines: every interval while any app runs, plus one line after
//! the last one stops. CPU % is per core (100% = one full core). These are the
//! numbers a node would report to a control plane.

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Instant;

use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

use super::Node;
use crate::apps::{App, Instance};
use crate::telemetry::format::{dur, mb, rate as rate_s};
use crate::telemetry::log::{cont, log, Event};

/// Every stats interval while any app is running (plus one line when the last
/// app stops). CPU % is per core: 100% = one full core.
pub async fn report(node: Arc<Node>) {
    let st = &node;
    let mut sys = System::new();
    let me = Pid::from_u32(std::process::id());
    let kind = ProcessRefreshKind::nothing().with_cpu().with_memory();
    // CPU usage is a delta between two refreshes, so prime it once.
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, kind);
    let mut was_running = false;
    let mut last_reqs: HashMap<String, u64> = HashMap::new();
    let mut last_at = Instant::now();
    let ncpu = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
    loop {
        tokio::time::sleep(st.cfg.stats_interval).await;
        let apps = st.apps.all();
        // One row per running copy.
        let running: Vec<(Arc<App>, Arc<Instance>)> =
            apps.iter().flat_map(|a| a.instances().into_iter().map(move |i| (a.clone(), i))).collect();
        let secs = last_at.elapsed().as_secs_f64().max(0.001);
        last_at = Instant::now();
        let mut rate = HashMap::new();
        for a in &apps {
            let n = a.counters.requests.load(Ordering::Relaxed);
            let prev = last_reqs.insert(a.name().to_string(), n).unwrap_or(0);
            rate.insert(a.name().to_string(), n.saturating_sub(prev) as f64 / secs);
        }

        let mut pids = vec![me];
        pids.extend(running.iter().map(|(_, l)| Pid::from_u32(l.pid)));
        sys.refresh_processes_specifics(ProcessesToUpdate::Some(&pids), true, kind);

        if running.is_empty() && !was_running {
            continue; // nothing running and already reported: stay quiet
        }
        was_running = !running.is_empty();

        let usage = |p: u32| {
            sys.process(Pid::from_u32(p)).map(|pr| (pr.cpu_usage(), pr.memory())).unwrap_or_default()
        };
        let (me_cpu, me_mem) = usage(std::process::id());
        // Rows of one app are next to each other.
        let apps_running = running.iter().enumerate().filter(|(n, (a, _))| *n == 0 || !Arc::ptr_eq(a, &running[n - 1].0)).count();
        let mut rows = Vec::new();
        let (mut cpu, mut mem) = (me_cpu, me_mem);
        let total_rate: f64 = rate.values().sum();
        for (a, l) in &running {
            let (pid, started) = (l.pid, l.started);
            let (c, m) = usage(pid);
            cpu += c;
            mem += m;
            let active = a.copy_in_flight(l.copy);
            let state = if active > 0 {
                format!("serving {active}")
            } else {
                let left = st.supervisor.idle_timeout_for(&l.spec).saturating_sub(a.copy_idle_for(l.copy));
                format!("idle, stops in {}", dur(left))
            };
            let crashes = a.counters.crashes.load(Ordering::Relaxed);
            rows.push(format!(
                "{:<8}  pid {pid:<6}  up {:>6}  cpu {:>6.1}%  mem {:>16}  reqs {:<5} {:>9}  conns {:<3}  {state}{}",
                match l.copy {
                    0 => a.name().to_string(),
                    k => format!("{}#{k}", a.name()),
                },
                dur(started.elapsed()),
                c,
                match l.spec.limits.memory {
                    Some(lim) => format!("{}/{}", mb(m), mb(lim)),
                    None => mb(m),
                },
                a.counters.requests.load(Ordering::Relaxed),
                format!("({}/s)", rate_s(rate.get(a.name()).copied().unwrap_or(0.0))),
                l.pool.open_count(),
                {
                    let kills = a.counters.limit_kills.load(Ordering::Relaxed);
                    let mut t = String::new();
                    if crashes > kills {
                        t += &format!("  crashes {}", crashes - kills);
                    }
                    if kills > 0 {
                        t += &format!("  over limit {kills}");
                    }
                    t
                },
            ));
        }
        log(
            Event::Stats,
            "-",
            format!(
                "{} app{} running{} | {} req/s | total cpu {:.1}% ({:.1}% of {ncpu} cores) mem {} | runtime cpu {:.1}% mem {}",
                apps_running,
                if apps_running == 1 { "" } else { "s" },
                match running.len() - apps_running {
                    0 => String::new(),
                    n => format!(" (+{n} cop{})", if n == 1 { "y" } else { "ies" }),
                },
                rate_s(total_rate),
                cpu,
                cpu / ncpu as f32,
                mb(mem),
                me_cpu,
                mb(me_mem),
            ),
        );
        for r in rows {
            cont(r);
        }
    }
}
