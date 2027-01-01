//! Database tables (SeaORM entities). The schema itself is created by
//! [`crate::db::migration`]; keep the two in step.

pub mod alert;
pub mod alert_webhook;
pub mod app;
pub mod app_count;
pub mod app_domain;
pub mod app_key;
pub mod app_minute;
pub mod app_output;
pub mod app_usage;
pub mod asset_bundle;
pub mod build;
pub mod email_change;
pub mod event;
pub mod github_repo;
pub mod identity;
pub mod invite;
pub mod lib_bundle;
pub mod log_drain;
pub mod member;
pub mod node;
pub mod oauth_code;
pub mod preview_var;
pub mod recovery_code;
pub mod removed_node;
pub mod request_log;
pub mod secret;
pub mod session;
pub mod setting;
pub mod team;
pub mod team_quota;
pub mod token;
pub mod two_step;
pub mod unused_file;
pub mod user;
