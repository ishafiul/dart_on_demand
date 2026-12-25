//! Two-step sign-in: a password, then a code from an authenticator app (or
//! one of ten recovery codes). People turn it on for themselves, and an
//! admin can require it of admins or of everyone.
//!
//! It guards signing in: the console, and `dod login`, which signs in there.
//! API tokens are made once signed in, and need no code.

mod handlers;
pub mod model;
pub mod repo;
mod service;
pub mod totp;

pub use handlers::router;
pub use service::TwoStep;
