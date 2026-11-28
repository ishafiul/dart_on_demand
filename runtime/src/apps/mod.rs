//! Apps and their processes.
//!
//! - [`gate`]: the lock-free "may a request enter?" state of one process.
//! - [`app`]: one app: its spec, its running instance, counters.
//! - [`registry`]: the apps the node knows, looked up by name.
//! - [`supervisor`]: starts, stops and restarts processes; the idle reaper.
//!
//! Today an app has at most one instance (process). Several instances per app
//! (scaling on one node) would make `App::instance` a list with one [`Gate`]
//! per instance, with the proxy picking the instance with the fewest requests
//! in flight; the supervisor would decide when to add or remove one.

pub mod app;
pub mod gate;
pub mod registry;
pub mod supervisor;

pub use app::{App, Instance};
pub use gate::Gate;
pub use registry::Registry;
pub use supervisor::Supervisor;
