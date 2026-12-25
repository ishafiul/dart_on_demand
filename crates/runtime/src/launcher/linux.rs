//! bubblewrap arguments for one app (Linux).
//!
//! The app sees a minimal filesystem: system libraries and certificates
//! read-only (system programs only with `subprocess = true`), its artifact and the Dart runtime read-only, its own directory
//! writable, a private /tmp, /proc and /dev; everything else is read-only. Own PID, IPC and UTS namespaces;
//! its own network namespace (loopback only) when `network = false`.

use std::path::{Path, PathBuf};

use crate::catalog::Limits;

/// The folder in an app's private directory that is its own file system, of
/// at most `disk` bytes, when bubblewrap can make one (`sized`).
pub const HOME: &str = "home";

/// With `sized`, HOME and TMPDIR are on one file system in memory (counted in
/// the app's memory) that holds `disk` bytes: more is "no space left", and the
/// folder all apps' sockets are in can't be filled.
pub fn bwrap_args(dir: &Path, reads: &[PathBuf], limits: &Limits, sized: bool) -> Vec<String> {
    let size = limits.disk.filter(|_| sized).map(|b| b.max(1 << 16).to_string());
    let mut a: Vec<String> = Vec::new();
    let mut push = |xs: &[&str]| a.extend(xs.iter().map(|s| s.to_string()));
    push(&["--die-with-parent", "--new-session", "--unshare-user-try", "--unshare-pid", "--unshare-ipc", "--unshare-uts", "--unshare-cgroup-try"]);
    if !limits.network {
        push(&["--unshare-net"]);
    }
    if limits.subprocess {
        push(&["--ro-bind", "/usr", "/usr", "--ro-bind-try", "/bin", "/bin", "--ro-bind-try", "/sbin", "/sbin"]);
    } else {
        // Libraries and data only: no programs mounted. (A program the app
        // writes into its own directory is stopped by the seccomp filter.)
        for p in ["/usr/lib", "/usr/lib64", "/usr/share/zoneinfo", "/usr/share/ca-certificates"] {
            push(&["--ro-bind-try", p, p]);
        }
    }
    for p in ["/lib", "/lib64", "/etc/ssl", "/etc/ca-certificates", "/etc/resolv.conf", "/etc/hosts", "/etc/nsswitch.conf", "/etc/localtime"] {
        push(&["--ro-bind-try", p, p]);
    }
    push(&["--proc", "/proc", "--dev", "/dev"]);
    if let Some(size) = &size {
        push(&["--size", size]);
    }
    push(&["--tmpfs", "/tmp"]);
    for r in reads {
        let r = r.display().to_string();
        a.extend(["--ro-bind".to_string(), r.clone(), r]);
    }
    let d = dir.display().to_string();
    a.extend(["--bind".to_string(), d.clone(), d.clone()]);
    if let Some(size) = size {
        // TMPDIR is inside, so a finished file can be moved out of it.
        a.extend(["--size".to_string(), size, "--tmpfs".to_string(), format!("{d}/{HOME}")]);
        a.extend(["--dir".to_string(), format!("{d}/{HOME}/tmp")]);
    }
    a.extend(["--chdir".to_string(), format!("{d}/{HOME}")]);
    // The sandbox's own root is a tmpfs; make it read-only so writes outside
    // the app's directory (and /tmp) fail instead of filling memory.
    a.extend(["--remount-ro".to_string(), "/".to_string()]);
    a
}

/// The first descendant of `root` running `exe` (via /proc).
pub fn find_descendant(root: u32, exe: &Path) -> Option<u32> {
    let mut queue = vec![root];
    while let Some(pid) = queue.pop() {
        if pid != root && std::fs::read_link(format!("/proc/{pid}/exe")).is_ok_and(|p| p == exe) {
            return Some(pid);
        }
        let kids = std::fs::read_to_string(format!("/proc/{pid}/task/{pid}/children")).unwrap_or_default();
        queue.extend(kids.split_whitespace().filter_map(|k| k.parse::<u32>().ok()));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn network_off_unshares_net() {
        let off = bwrap_args(Path::new("/r/a1"), &[PathBuf::from("/x.aot")], &Limits { network: false, ..Limits::default() }, true);
        assert!(off.contains(&"--unshare-net".to_string()));
        assert!(off.windows(3).any(|w| w == ["--bind", "/r/a1", "/r/a1"]));
        let on = bwrap_args(Path::new("/r/a1"), &[], &Limits::default(), true);
        assert!(!on.contains(&"--unshare-net".to_string()));
        // No programs unless subprocess = true.
        assert!(!on.windows(2).any(|w| w == ["/usr", "/usr"]));
        let sub = bwrap_args(Path::new("/r/a1"), &[], &Limits { subprocess: true, ..Limits::default() }, true);
        assert!(sub.windows(3).any(|w| w == ["--ro-bind", "/usr", "/usr"]));
    }

    #[test]
    fn home_has_the_disk_limits_size() {
        let limits = Limits { disk: Some(1 << 20), ..Limits::default() };
        let has = |a: &[String]| a.windows(4).any(|w| w == ["--size", "1048576", "--tmpfs", "/r/a1/home"]);
        assert!(has(&bwrap_args(Path::new("/r/a1"), &[], &limits, true)));
        // An older bubblewrap, or no limit: the folder itself.
        assert!(!has(&bwrap_args(Path::new("/r/a1"), &[], &limits, false)));
        assert!(!bwrap_args(Path::new("/r/a1"), &[], &Limits::default(), true).contains(&"--size".to_string()));
    }
}
