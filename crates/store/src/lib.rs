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
