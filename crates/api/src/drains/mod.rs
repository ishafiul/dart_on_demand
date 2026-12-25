//! Log drains: what apps print and the requests they got, sent on to another
//! service as they come in.
//!
//! Nodes report logs to this service, which keeps them for some days. Each
//! drain remembers the last row that arrived, and every two seconds sends
//! what came after it ([`format`]). So nothing is lost when the other service
//! or this one is away for a while, up to what is kept here; and a batch whose
//! answer got lost is sent twice.

mod format;
mod handlers;
pub mod model;
mod service;

pub use handlers::router;
pub use service::DrainService;
