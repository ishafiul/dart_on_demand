//! Apps' key-value stores, for the console: which stores an app has, how
//! many writes it made this month, and its keys and values.
//!
//! Nodes own the stores, but every acknowledged write is also in the bucket
//! (see `store::kv`), so this service reads them from there. It works while
//! the app is asleep and needs no connection to the nodes. A write made in
//! the last moments may show a second or so later. Changes are made by a node
//! (see `crate::work`).

mod cache;
mod handlers;
pub mod model;
mod service;

pub use handlers::router;
pub(crate) use service::{live, now_ms, this_month};
pub use service::KvService;
