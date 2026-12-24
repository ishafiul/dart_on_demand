//! Apps' queues, for the console: how many messages wait in each, which were
//! moved there after failing, and the month's count against the limit.
//!
//! Read from the bucket like [`crate::kv`], so it works while the app sleeps.
//! A message being handled still counts as waiting: only the node that
//! handles it knows (see `store::queue`).

mod handlers;
pub mod model;
mod service;

pub use handlers::router;
pub use service::QueueService;
