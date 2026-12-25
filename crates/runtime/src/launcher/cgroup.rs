//! cgroup v2 limits per app process (Linux): memory.max, cpu.max, pids.max.
//!
//! The node needs a cgroup it may manage (delegated): `RUNTIME_CGROUP`, or by
//! default the one it runs in (e.g. under `systemd-run --user -p Delegate=yes`,
//! or a container's own cgroup namespace). Layout under that root:
//!
//! ```text
//! <root>/node/     the runtime itself (cgroup v2 allows no processes in a
//!                  cgroup that hands controllers to children)
//! <root>/apps/aN/  one per app process, with its limits
//! <root>/apps/net-<app>/aN/  the same, for an app with addresses of its own
//!                  in RUNTIME_APPS_PRIVATE_ALLOW: the firewall knows it by
//!                  that name (install.sh)
//! ```

use std::os::fd::{IntoRawFd, RawFd};
use std::path::{Path, PathBuf};

use crate::catalog::Limits;

const CONTROLLERS: &[&str] = &["memory", "cpu", "pids"];

pub struct Cgroups {
    root: PathBuf,
    apps: PathBuf,
    /// The apps with a group of their own in `apps`.
    own: Vec<String>,
}

fn write(path: &Path, value: &str) -> Result<(), String> {
    std::fs::write(path, value).map_err(|e| format!("write {value:?} to {}: {e}", path.display()))
}

fn own_cgroup() -> Result<PathBuf, String> {
    let text = std::fs::read_to_string("/proc/self/cgroup").map_err(|e| format!("/proc/self/cgroup: {e}"))?;
    let rel = text.lines().find_map(|l| l.strip_prefix("0::")).ok_or("not on cgroup v2")?;
    Ok(Path::new("/sys/fs/cgroup").join(rel.trim_start_matches('/')))
}

fn net_group(app: &str) -> String {
    format!("net-{app}")
}

impl Cgroups {
    pub fn setup(root: Option<PathBuf>, own_groups: &[String]) -> Result<Cgroups, String> {
        let own = own_cgroup()?;
        let root = root.unwrap_or_else(|| own.clone());
        let available = std::fs::read_to_string(root.join("cgroup.controllers"))
            .map_err(|e| format!("{} is not a cgroup v2 directory: {e}", root.display()))?;
        let missing: Vec<&str> = CONTROLLERS.iter().copied().filter(|c| !available.split_whitespace().any(|a| a == *c)).collect();
        if !missing.is_empty() {
            return Err(format!("controllers {} not delegated to {}", missing.join(", "), root.display()));
        }
        if own == root {
            // Move ourselves out of the root, which will hand controllers down.
            let node = root.join("node");
            let _ = std::fs::create_dir(&node);
            write(&node.join("cgroup.procs"), &std::process::id().to_string())?;
        }
        let enable = CONTROLLERS.iter().map(|c| format!("+{c}")).collect::<Vec<_>>().join(" ");
        write(&root.join("cgroup.subtree_control"), &enable)?;
        let apps = root.join("apps");
        let _ = std::fs::create_dir(&apps);
        write(&apps.join("cgroup.subtree_control"), &enable)?;
        for app in own_groups {
            let group = apps.join(net_group(app));
            let _ = std::fs::create_dir(&group);
            write(&group.join("cgroup.subtree_control"), &enable)?;
        }
        Ok(Cgroups { root, apps, own: own_groups.to_vec() })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// A fresh cgroup for one process of an app, named after its directory.
    pub fn create(&self, app: &str, dir: &Path, limits: &Limits) -> Result<Group, String> {
        let id = dir.file_name().and_then(|n| n.to_str()).unwrap_or(app);
        let parent = if self.own.iter().any(|a| a == app) { self.apps.join(net_group(app)) } else { self.apps.clone() };
        let path = parent.join(id);
        if path.exists() {
            drop(Group { path: path.clone() }); // left over from a crash: kill and remove
        }
        std::fs::create_dir(&path).map_err(|e| format!("create cgroup {}: {e}", path.display()))?;
        let g = Group { path };
        let mem = limits.memory.map(|b| b.to_string()).unwrap_or_else(|| "max".into());
        write(&g.path.join("memory.max"), &mem)?;
        let _ = write(&g.path.join("memory.swap.max"), if limits.memory.is_some() { "0" } else { "max" });
        let cpu = limits.cpu.map(|c| format!("{} 100000", ((c * 100_000.0) as u64).max(1000))).unwrap_or_else(|| "max 100000".into());
        write(&g.path.join("cpu.max"), &cpu)?;
        let pids = limits.processes.map(|n| n.to_string()).unwrap_or_else(|| "max".into());
        write(&g.path.join("pids.max"), &pids)?;
        Ok(g)
    }
}

/// One app process's cgroup. Dropping it kills what's left and removes it.
pub struct Group {
    path: PathBuf,
}

impl Group {
    /// An fd for `cgroup.procs`, written by the child before exec.
    pub fn procs_fd(&self) -> Result<RawFd, String> {
        let f = std::fs::OpenOptions::new()
            .write(true)
            .open(self.path.join("cgroup.procs"))
            .map_err(|e| format!("open {}/cgroup.procs: {e}", self.path.display()))?;
        Ok(f.into_raw_fd())
    }

    /// How many times the kernel killed a process here for memory.
    pub fn oom_kills(&self) -> u64 {
        std::fs::read_to_string(self.path.join("memory.events"))
            .ok()
            .and_then(|t| t.lines().find_map(|l| l.strip_prefix("oom_kill ")?.trim().parse().ok()))
            .unwrap_or(0)
    }

    /// Peak memory, if the kernel reports it (memory.peak).
    pub fn memory_peak(&self) -> Option<u64> {
        std::fs::read_to_string(self.path.join("memory.peak")).ok()?.trim().parse().ok()
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        let _ = std::fs::write(self.path.join("cgroup.kill"), "1");
        for _ in 0..50 {
            if std::fs::remove_dir(&self.path).is_ok() || !self.path.exists() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }
}
