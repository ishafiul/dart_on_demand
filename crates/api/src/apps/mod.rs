//! Apps: builds are uploaded to a team, then deployed under an app name.
//! What is live is written to the bucket, which the nodes poll; this
//! service is the only thing that holds the bucket's keys.

mod handlers;
pub mod model;
pub mod repo;
pub(crate) mod service;
mod tidy;
mod transfer;

pub use handlers::router;
pub use service::AppService;
