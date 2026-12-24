//! App secrets (`dod env`): write-only for people, readable by nodes.
//!
//! Team members set, replace and remove values, and see names only; no one
//! reads a value back through the API, admins included. Values are
//! encrypted at rest ([`crypto`]).
//!
//! Every change bumps the app's secrets revision, seals the values into the
//! bucket with the fleet's env key (`apps/<name>/env/<rev>.sealed`, see
//! [`store::envseal`]), then writes the revision into the bucket's
//! `current.json`; nodes see it on their next poll and restart the app with
//! the new values (same build, no redeploy). A node opens the sealed values
//! with the env key it fetched (`GET /v1/node/env-key`), so it starts
//! apps without this service; it asks this service for the values
//! (`GET /v1/node/apps/<name>/env`) only when it has no key yet.

pub mod crypto;
mod handlers;
pub mod model;
pub mod repo;
mod service;

pub use handlers::router;
pub use service::{replace_env_key, SecretService};
