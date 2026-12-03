//! CPU and memory of the node and its app processes, sampled while a test runs.
//! CPU % is per core (100% = one full core). Memory is RSS, so app totals
//! count the pages they share (the Dart runtime's code) once per app.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use serde::Serialize;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

/// One look at the node and its apps.
#[derive(Clone, Copy, Default)]
pub struct Snapshot {
    pub node_cpu: f32,
    pub node_rss: u64,
    pub apps_cpu: f32,
    pub apps_rss: u64,
    /// Running app processes (copies included).
    pub apps: usize,
}

/// Averages and peaks over a test.
#[derive(Serialize, Clone, Default)]
pub struct Usage {
    pub node_cpu_pct: f64,
    pub node_rss_mb: f64,
    pub apps_cpu_pct: f64,
    pub apps_rss_mb: f64,
    pub app_processes: usize,
}

fn mb(b: u64) -> f64 {
    b as f64 / (1024.0 * 1024.0)
}

/// The node's process and its descendants.
pub struct Probe {
    sys: System,
    pid: Pid,
}

impl Probe {
    pub fn new(pid: u32) -> Probe {
        let mut p = Probe { sys: System::new(), pid: Pid::from_u32(pid) };
        p.refresh(); // CPU is a delta between two refreshes
        p
    }

    fn refresh(&mut self) {
        let kind = ProcessRefreshKind::nothing().with_cpu().with_memory();
        self.sys.refresh_processes_specifics(ProcessesToUpdate::All, true, kind);
    }

    /// Process ids under the node, at any depth. On Linux sysinfo lists
    /// threads too, each with its process's memory: they're left out.
    pub fn descendants(&self) -> Vec<Pid> {
        let mut children: HashMap<Pid, Vec<Pid>> = HashMap::new();
        for (pid, p) in self.sys.processes() {
            if p.thread_kind().is_some() {
                continue;
            }
            if let Some(parent) = p.parent() {
                children.entry(parent).or_default().push(*pid);
            }
        }
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let mut stack = vec![self.pid];
        while let Some(p) = stack.pop() {
            for c in children.get(&p).into_iter().flatten() {
                if seen.insert(*c) {
                    out.push(*c);
                    stack.push(*c);
                }
            }
        }
        out
    }

    pub fn snapshot(&mut self) -> Snapshot {
        self.refresh();
        let mut s = Snapshot::default();
        if let Some(p) = self.sys.process(self.pid) {
            s.node_cpu = p.cpu_usage();
            s.node_rss = p.memory();
        }
        for pid in self.descendants() {
            let Some(p) = self.sys.process(pid) else { continue };
            s.apps_cpu += p.cpu_usage();
            s.apps_rss += p.memory();
            // Every process under the node is an app, except the sandbox's
            // own (bubblewrap runs two above each app). Not matched by name:
            // the Dart VM may rename its process.
            if p.name() != "bwrap" {
                s.apps += 1;
            }
        }
        s
    }
}

pub struct Sampler {
    stop: Arc<AtomicBool>,
    handle: JoinHandle<Vec<Snapshot>>,
}

impl Sampler {
    /// Samples every `every`, starting after `delay` (the warm-up).
    pub fn start(pid: u32, delay: Duration, every: Duration) -> Sampler {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let handle = std::thread::spawn(move || {
            std::thread::sleep(delay);
            let mut probe = Probe::new(pid);
            let mut out = Vec::new();
            while !flag.load(Ordering::Relaxed) {
                std::thread::sleep(every);
                out.push(probe.snapshot());
            }
            out
        });
        Sampler { stop, handle }
    }

    pub fn finish(self) -> Usage {
        self.stop.store(true, Ordering::Relaxed);
        let samples = self.handle.join().unwrap_or_default();
        summarize(&samples)
    }
}

pub fn summarize(samples: &[Snapshot]) -> Usage {
    if samples.is_empty() {
        return Usage::default();
    }
    let n = samples.len() as f64;
    Usage {
        node_cpu_pct: samples.iter().map(|s| s.node_cpu as f64).sum::<f64>() / n,
        node_rss_mb: mb(samples.iter().map(|s| s.node_rss).max().unwrap_or(0)),
        apps_cpu_pct: samples.iter().map(|s| s.apps_cpu as f64).sum::<f64>() / n,
        apps_rss_mb: mb(samples.iter().map(|s| s.apps_rss).max().unwrap_or(0)),
        app_processes: samples.iter().map(|s| s.apps).max().unwrap_or(0),
    }
}
