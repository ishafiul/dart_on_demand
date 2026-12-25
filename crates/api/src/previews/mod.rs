//! Previews: a version of an app to try before it goes live.
//!
//! A preview is an app of its own (`apps.preview_of`), so it has an address,
//! logs, limits and stored data like any other, and nodes hardly know the
//! difference: they don't run its cron jobs, and one that shares its app's
//! data uses that app's KV stores (`Manifest::kv_of`). It goes when its time
//! is over, with all it stored.

mod handlers;
pub mod model;
mod service;

pub use handlers::router;
pub use service::PreviewService;
