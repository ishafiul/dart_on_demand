//! Apps' cron jobs, for the console: when each runs next, and how its last
//! run went. Read from the bucket like [`crate::kv`], so it works while the
//! app sleeps.

mod handlers;
pub mod model;
mod service;

pub use handlers::router;
pub use service::CronService;
