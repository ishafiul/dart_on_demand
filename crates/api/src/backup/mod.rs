//! Backups of what only the deploy service has: its database (accounts,
//! teams, tokens, domains, encrypted app secrets) and the master key. Apps
//! and their data are in the bucket and aren't part of it.
//!
//! Each backup is one encrypted [`file`], made every day into `backups/` in
//! the bucket (or `API_BACKUP_BUCKET`). The recovery key that opens it is in
//! `backup.key` beside the master key; the operator keeps a copy elsewhere.
//! [`restore`] puts one back, here or on a new server.

pub mod file;
mod handlers;
pub mod model;
pub mod restore;
mod service;

pub use file::BackupKey;
pub use handlers::router;
pub use service::{fetch, list, BackupConfig, BackupService};
