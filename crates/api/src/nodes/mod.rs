//! Runtime nodes: an admin adds one and gets its token, which the node uses
//! (`RUNTIME_NODE_TOKEN`) to fetch app secrets.

mod handlers;
pub mod model;
pub mod repo;
mod service;

pub use handlers::router;
pub use service::NodeService;
