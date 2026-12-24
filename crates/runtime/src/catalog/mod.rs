//! Which apps exist, and what to run for each.
//!
//! - [`DirCatalog`]: files in a directory, `apps/<name>.aot` plus optional
//!   `apps/<name>.toml`. Edits apply on the next cold start.
//! - [`BucketCatalog`]: builds deployed with `dod deploy` into a bucket
//!   (`store::bucket`). Each deploy is a version; the node notices a new one
//!   within a poll and moves the app to it.
//!
//! The spec is loaded again at every start.

pub mod bucket;
pub mod secrets;
mod dir;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

pub use bucket::BucketCatalog;
pub use dir::DirCatalog;
pub use store::settings as limits;
pub use store::settings::{Limits, Listen};
pub use store::valid_name;

/// Everything needed to run one app.
#[derive(Clone, Debug)]
pub struct AppSpec {
    pub name: String,
    /// The compiled snapshot (`.aot`), on local disk.
    pub artifact: PathBuf,
    /// The folder it runs from when it has native libraries: `bin/` holds
    /// the snapshot and `lib/` the libraries it loads (`../lib/` from the
    /// snapshot). The app may read all of it. None: just the snapshot.
    pub root: Option<PathBuf>,
    pub limits: Limits,
    /// Extra environment for the app (e.g. DATABASE_URL). The app gets only
    /// these plus the few the runtime sets, never the runtime's own.
    pub env: BTreeMap<String, String>,
    /// How the runtime reaches it: its Unix socket, or a TCP port.
    pub listen: Listen,
    /// Command-line arguments after the snapshot.
    pub args: Vec<String>,
    /// The deployed version, for catalogs that have versions.
    pub version: Option<String>,
    /// Its own idle timeout (settings `idle_timeout`); None: the node's.
    pub idle_timeout: Option<std::time::Duration>,
    /// Most copies to run when busy (settings `max_copies`); None: the node's.
    pub max_copies: Option<usize>,
    /// Most requests one copy works on at once (settings `max_in_flight`);
    /// None: the node's.
    pub max_in_flight: Option<usize>,
    /// Its `[[kv]]` bindings.
    pub kv: Vec<String>,
    /// Its `[[durable_objects]]` bindings.
    pub objects: Vec<String>,
    /// Its `[[queue]]` names.
    pub queues: Vec<String>,
    /// Its `[[postgres]]` databases, reached through the node's pool.
    pub postgres: Vec<limits::PostgresBinding>,
}

/// An app's static files, as the node serves them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Site {
    /// The id (sha256) of their bundle.
    pub assets: String,
    /// A single-page app: a page the browser asks for that no file has gets
    /// `index.html`.
    pub spa: bool,
    /// A static site: no build, so nothing to start. A request no file
    /// answers gets 404 (`404.html` when there is one).
    pub only: bool,
}

/// A bundle of static files on local disk.
#[derive(Clone, Debug)]
pub struct Files {
    pub dir: PathBuf,
    /// Its `_headers` and `_redirects`.
    pub rules: Arc<store::rules::Rules>,
}

/// What the catalog currently says about an app, without loading it.
#[derive(Debug, PartialEq, Eq)]
pub enum Revision {
    /// This catalog doesn't track versions (a directory of files).
    Unversioned,
    /// The app was removed.
    Missing,
    /// The version now deployed.
    Is(String),
}

/// Told which apps were removed, so what they stored goes too.
pub trait Removals: Send + Sync {
    fn removed(&self, apps: &[String]);
    /// The apps that exist, on the first full read: data of any other app is
    /// left from one removed while the node was down.
    fn keep_only(&self, live: &[String]);
}

impl Removals for crate::platform::Platform {
    fn removed(&self, apps: &[String]) {
        crate::platform::Platform::removed(self, apps)
    }

    fn keep_only(&self, live: &[String]) {
        crate::platform::Platform::keep_only(self, live)
    }
}

pub trait Catalog: Send + Sync {
    /// Whether an app called `name` exists (cheap; checked on first request).
    fn exists(&self, name: &str) -> bool;
    /// The app's current spec: None if it no longer exists, Err if its
    /// settings are invalid or its build can't be fetched. May block (it can
    /// download a build); callers on the async runtime use `spawn_blocking`.
    fn load(&self, name: &str) -> Result<Option<AppSpec>, String>;
    /// Names of all apps, sorted.
    fn names(&self) -> Vec<String>;
    /// Where apps come from, for the log.
    fn describe(&self) -> String;
    /// The current version, from memory. The supervisor compares it with
    /// the running process's to move to a new deploy or stop a removed app.
    fn revision(&self, _name: &str) -> Revision {
        Revision::Unversioned
    }
    /// Every app that has a server, and its live version's settings file
    /// (empty: none). Cheap: from memory, or from files next to the apps.
    fn all_settings(&self) -> BTreeMap<String, String>;
    /// The app's static files, from memory; None if it has none.
    fn site(&self, _name: &str) -> Option<Site> {
        None
    }
    /// Where static files `id` are on local disk, if they're there already
    /// (cheap: no disk access).
    fn assets_ready(&self, _id: &str) -> Option<Files> {
        None
    }
    /// Downloads and unpacks static files `id`, if needed. Blocks: callers
    /// on the async runtime use `spawn_blocking`.
    fn fetch_assets(&self, id: &str) -> Result<Files, String> {
        Err(format!("assets {id}: this catalog has none"))
    }
}
