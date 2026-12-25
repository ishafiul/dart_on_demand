//! Apps and their processes.
//!
//! - [`gate`]: the lock-free "may a request enter?" state of one process.
//! - [`app`]: one app: its copies (processes, each with a [`Gate`]), counters.
//! - [`crashes`]: how long an app that keeps crashing waits for its next start.
//! - [`disk`]: how much an app keeps in its private folder.
//! - [`rate`]: `[rate_limit]`: requests a minute, per visitor and app.
//! - [`registry`]: the apps the node knows, looked up by name.
//! - [`scale`]: when a busy app gets more copies, and when they go.
//! - [`supervisor`]: starts, stops and restarts processes; the idle reaper.
//!
//! An app runs one copy, and more while one isn't enough (up to its
//! `max_copies`). Requests go to the copy with the fewest in flight. Durable
//! objects always run in copy 0, so each object still lives in one process.

pub mod app;
pub mod crashes;
pub mod disk;
pub mod gate;
pub mod rate;
pub mod registry;
pub mod scale;
pub mod supervisor;

pub use app::{App, Instance};
pub use gate::Gate;
pub use registry::Registry;
pub use supervisor::Supervisor;
