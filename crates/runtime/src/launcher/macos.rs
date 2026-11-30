//! The `sandbox-exec` profile for one app (macOS).
//!
//! Starts from "allow" and takes away what an app must not do; later rules
//! win, so each deny is followed by the exceptions the app needs. Paths must
//! be real paths (`/private/tmp`, not `/tmp`).

use std::fmt::Write;
use std::path::{Path, PathBuf};

use crate::catalog::Limits;

/// Places with other people's and other apps' data.
const PRIVATE: &[&str] = &["/Users", "/Volumes", "/private/var/folders", "/private/tmp", "/private/var/tmp", "/private/var/root"];

pub fn profile(dir: &Path, reads: &[PathBuf], limits: &Limits) -> String {
    let dir = q(dir);
    let mut p = String::from("(version 1)\n(allow default)\n");
    // Writes: only its own directory (and harmless devices).
    let _ = writeln!(
        p,
        "(deny file-write* (require-not (require-any (subpath {dir}) (literal \"/dev/null\") (literal \"/dev/zero\") (literal \"/dev/dtracehelper\"))))"
    );
    // Reads: not home folders, temp dirs or other apps; metadata stays
    // readable, since resolving a path needs it.
    let _ = writeln!(p, "(deny file-read-data {})", any(PRIVATE.iter().map(|s| format!("(subpath \"{s}\")"))));
    let _ = writeln!(
        p,
        "(allow file-read-data (subpath {dir}) {})",
        reads.iter().map(|r| if r.is_dir() { format!("(subpath {})", q(r)) } else { format!("(literal {})", q(r)) }).collect::<Vec<_>>().join(" ")
    );
    // Other apps' sockets live in temp dirs too.
    let _ = writeln!(p, "(deny network-outbound (remote unix-socket (subpath \"/private/tmp\")))");
    // Its own directory holds its platform socket (kv).
    let _ = writeln!(p, "(allow network-outbound (remote unix-socket (subpath {dir})))");
    if !limits.subprocess {
        p.push_str("(deny process-fork)\n");
    }
    if !limits.network {
        p.push_str("(deny network-outbound (remote ip))\n");
    }
    p
}

fn any(items: impl Iterator<Item = String>) -> String {
    format!("(require-any {})", items.collect::<Vec<_>>().join(" "))
}

/// A quoted SBPL string.
fn q(p: &Path) -> String {
    format!("\"{}\"", p.display().to_string().replace('\\', "\\\\").replace('"', "\\\""))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_has_the_rules() {
        let l = Limits { network: false, ..Limits::default() };
        let p = profile(Path::new("/private/tmp/r/a1"), &[PathBuf::from("/x/app.aot")], &l);
        assert!(p.contains("(subpath \"/private/tmp/r/a1\")"));
        assert!(p.contains("(literal \"/x/app.aot\")"));
        assert!(p.contains("(deny process-fork)"));
        assert!(p.contains("(deny network-outbound (remote ip))"));
        // Other apps' sockets are off limits; its own platform socket isn't,
        // and that rule comes later, so it wins.
        let deny = p.find("(deny network-outbound (remote unix-socket").unwrap();
        let own = p.find("(allow network-outbound (remote unix-socket (subpath \"/private/tmp/r/a1\")))").unwrap();
        assert!(own > deny);
        let open = profile(Path::new("/d"), &[], &Limits { subprocess: true, ..Limits::default() });
        assert!(!open.contains("process-fork") && !open.contains("(remote ip)"));
    }
}
