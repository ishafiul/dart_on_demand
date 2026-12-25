//! What a team may use in all: apps, their memory, builds, stored data and KV
//! writes. An admin sets one quota for every team, and others for some.
//!
//! Deploys and uploads are checked here. Stored data and KV writes happen on
//! the nodes: each says what its apps use every few seconds, and hears which
//! of them must stop ([`QuotaService::held`]), so a team can go over by a few
//! seconds' worth.

mod handlers;
pub mod model;
mod service;

pub use handlers::router;
pub use service::{QuotaService, Said};
