//! Which apps exist, and what to run for each.
//!
//! Today apps are files: `apps/<name>.aot`, with optional settings in
//! `apps/<name>.toml` ([`DirCatalog`]). A deploy API would be another
//! [`Catalog`]: it stores uploaded builds and versions and returns the current
//! one. The spec is loaded again at every start, so edits apply on the next
//! cold start.

mod dir;
pub mod limits;

use std::collections::BTreeMap;
use std::path::PathBuf;

pub use dir::DirCatalog;
pub use limits::Limits;

/// Everything needed to run one app.
#[derive(Clone, Debug)]
pub struct AppSpec {
    pub name: String,
    /// The compiled snapshot (`.aot`).
    pub artifact: PathBuf,
    pub limits: Limits,
    /// Extra environment for the app (e.g. DATABASE_URL). The app gets only
    /// these plus the few the runtime sets, never the runtime's own.
    pub env: BTreeMap<String, String>,
}

pub trait Catalog: Send + Sync {
    /// Whether an app called `name` exists (cheap; checked on first request).
    fn exists(&self, name: &str) -> bool;
    /// The app's current spec: None if it no longer exists, Err if its
    /// settings are invalid.
    fn load(&self, name: &str) -> Result<Option<AppSpec>, String>;
    /// Names of all apps, sorted.
    fn names(&self) -> Vec<String>;
    /// Where apps come from, for the log.
    fn describe(&self) -> String;
}
