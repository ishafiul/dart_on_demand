//! Database tables (SeaORM entities). The schema itself is created by
//! [`crate::db::migration`]; keep the two in step.

pub mod app;
pub mod app_key;
pub mod build;
pub mod event;
pub mod invite;
pub mod member;
pub mod node;
pub mod oauth_code;
pub mod secret;
pub mod session;
pub mod team;
pub mod token;
pub mod user;
