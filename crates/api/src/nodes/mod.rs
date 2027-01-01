//! Runtime nodes: an admin adds one and gets its token, which the node uses
//! (`RUNTIME_NODE_TOKEN`) to report, fetch app secrets, and (on a new
//! machine) get the shared bucket's settings. Admins pause and resume nodes.

mod handlers;
pub mod links;
pub mod model;
pub mod repo;
mod service;

pub use handlers::router;
pub use service::{Fleet, NodeService};
