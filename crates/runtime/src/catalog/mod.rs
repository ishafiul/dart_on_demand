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

use store::bucket::Manifest;
use store::settings::RequestRules;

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
    /// How long its answer may take to start (settings `request_timeout`);
    /// None: the node's.
    pub request_timeout: Option<std::time::Duration>,
    /// Its main address, when that is a domain of its own.
    pub main_domain: Option<String>,
    /// The app whose KV stores it uses, for a preview that shares them.
    pub kv_of: Option<String>,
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

impl Files {
    /// Where gzip copies of its files are, once they're made: the same paths,
    /// only the files that got smaller.
    pub fn gzipped(&self) -> PathBuf {
        self.dir.with_extension("gz")
    }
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

/// Told which apps went offline, and whose data to delete. An app missing
/// from the bucket is no reason to delete anything: the bucket may be the
/// wrong one, and an offline app can come back.
pub trait Removals: Send + Sync {
    fn offline(&self, apps: &[String]);
    /// Its team deleted what it stored.
    fn erase(&self, app: &str);
    /// The apps with data on this node's disk.
    fn stored(&self) -> Vec<String>;
}

impl Removals for crate::platform::Platform {
    fn offline(&self, apps: &[String]) {
        crate::platform::Platform::offline(self, apps)
    }

    fn erase(&self, app: &str) {
        crate::platform::Platform::erase(self, app)
    }

    fn stored(&self) -> Vec<String> {
        self.kv.local_apps()
    }
}

pub trait Catalog: Send + Sync {
    /// Whether an app called `name` exists (cheap; checked on first request).
    fn exists(&self, name: &str) -> bool;
    /// The app's current spec: None if it no longer exists, Err if its
    /// settings are invalid or its build can't be fetched. May block (it can
    /// download a build); callers on the async runtime use `spawn_blocking`.
    fn load(&self, name: &str) -> Result<Option<AppSpec>, String>;
    /// The spec of a version that isn't live, to check it. Blocks like
    /// [`Catalog::load`].
    fn load_version(&self, _m: &Manifest) -> Result<AppSpec, String> {
        Err("this node runs apps from a folder, not deployed ones".into())
    }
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

    /// The live version is a preview of another app: its `[[cron]]` jobs
    /// don't run.
    fn is_preview(&self, _name: &str) -> bool {
        false
    }
    /// What the request log keeps of the app's requests and how many it takes,
    /// as its live version says. Asked on every request.
    fn request_rules(&self, name: &str) -> Arc<RequestRules>;
    /// Whether a node with this platform and Dart version can run the app's
    /// live version. From memory.
    fn runs_on(&self, _name: &str, _target: &str, _dart: &str) -> bool {
        true
    }
    /// The app whose own domain this is (lower case, no port), from memory.
    fn by_domain(&self, _host: &str) -> Option<String> {
        None
    }
    /// The app's main domain, where its other addresses lead; from memory.
    fn main_domain(&self, _name: &str) -> Option<String> {
        None
    }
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
