//! The bucket format, shared by the runtime (which reads it) and the `dod`
//! CLI (which writes it).
//!
//! - [`assets`]: an app's static files, packed into one bundle.
//! - [`blob`]: the storage itself (today a directory; later S3, R2, GCS).
//! - [`bucket`]: the layout on top of it: builds, versions, the live version.
//! - [`metrics`]: numbers for Prometheus.
//! - [`queue`]: a queue's messages, in its kv cell.
//! - [`settings`]: an app's limits and env, as written in its `.toml`.
//! - [`url`]: each app's public address, from one pattern.
//! - [`work`]: what the deploy service asks a node to do to an app's data.

pub mod assets;
pub mod blob;
pub mod bucket;
pub mod cron;
pub mod envseal;
pub mod kv;
pub mod metrics;
pub mod queue;
pub mod rules;
pub mod settings;
pub mod url;
pub mod work;

/// App names: letters, digits, `-` and `_`, at most 64. They become a
/// subdomain, a bucket key and part of a path, so nothing else is allowed.
pub fn valid_name(n: &str) -> bool {
    !n.is_empty() && n.len() <= 64 && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// This build's version: the release tag CI builds it for (`DOD_VERSION`,
/// like `v0.4.0`), else the crate version with `-dev`. The same for `dod`,
/// the node and the deploy service.
pub const VERSION: &str = match option_env!("DOD_VERSION") {
    Some(v) => v,
    None => concat!(env!("CARGO_PKG_VERSION"), "-dev"),
};

/// `v1.2.3` -> (1, 2, 3). None for anything else: development builds,
/// prereleases (`v1.2.3-rc.1`) and garbage, which are never updated to or from.
pub fn release(v: &str) -> Option<(u64, u64, u64)> {
    let mut parts = v.strip_prefix('v')?.split('.');
    let mut n = || parts.next()?.parse::<u64>().ok();
    let r = (n()?, n()?, n()?);
    parts.next().is_none().then_some(r)
}

/// Both are releases, and `a` is the newer one.
pub fn newer(a: &str, b: &str) -> bool {
    matches!((release(a), release(b)), (Some(a), Some(b)) if a > b)
}

/// The header in which the deploy service tells signed-in clients its
/// version, so `dod` can say when it is the older one.
pub const VERSION_HEADER: &str = "x-dod-version";

#[cfg(test)]
mod tests {
    use super::{newer, release};

    #[test]
    fn releases() {
        assert_eq!(release("v0.12.3"), Some((0, 12, 3)));
        for bad in ["0.1.2", "v0.1", "v0.1.2.3", "v0.1.2-rc.1", "0.0.1-dev", "dev-abc1234", ""] {
            assert_eq!(release(bad), None, "{bad}");
        }
        assert!(newer("v0.8.1", "v0.8.0") && !newer("v0.8.0", "v0.8.1"), "a patch counts");
        assert!(newer("v0.10.0", "v0.9.9") && !newer("v0.3.0", "v0.3.0") && !newer("v0.2.0", "v0.3.0"));
        assert!(!newer("v0.3.0", "0.0.1-dev"), "development builds aren't updated");
    }
}
