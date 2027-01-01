//! Updating every machine from the console.
//!
//! The service checks the project's latest release every hour
//! ([`UpdateService::watch`]), and when an admin asks. An admin starts an update: that release
//! becomes the fleet's target, and each node hears it in the answer to its
//! report ([`UpdateService::instruction`]). The node writes it into its
//! update request file, and a root-owned systemd unit the installer made
//! runs the installer for that release there. Machines that joined go
//! first; the main one (with this service) only once every other online
//! node runs the target, since updating it restarts this service.
//!
//! A machine updates only to an official release newer than its own: the
//! unit checks that, so even a node token or the `dod` user can't make it
//! run anything else.

mod handlers;
pub mod model;
mod service;

pub use handlers::router;
pub use service::{UpdateConfig, UpdateService};
