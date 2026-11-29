//! App secrets (`dod env`): write-only for people, readable by nodes.
//!
//! Team members set, replace and remove values, and see names only; no one
//! reads a value back through the API, admins included. Values are
//! encrypted at rest ([`crypto`]). A node fetches an app's values with its
//! node token when it starts the app, and keeps them in memory only.
//!
//! Every change bumps the app's secrets revision and writes it into the
//! bucket's `current.json`; nodes see it on their next poll and restart the
//! app with the new values (same build, no redeploy).

pub mod crypto;
mod handlers;
pub mod model;
pub mod repo;
mod service;

pub use handlers::router;
pub use service::SecretService;
