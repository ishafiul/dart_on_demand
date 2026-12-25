//! Alerts: people hear about problems without looking for them.
//!
//! Every half minute the service looks for problems ([`find`]): a node that
//! went offline, an app that keeps crashing or answers many requests with an
//! error, a limit that was reached, a certificate that isn't renewed, a
//! backup that failed. When one starts, those it concerns get an email and a
//! message to their webhooks ([`webhook`]), and again once it is over. What is
//! wrong with the server goes to its admins, what is wrong with an app to its
//! team's owners.
//!
//! Problems are kept in the database, so a restart of the service neither
//! repeats nor forgets one. One that comes and goes is over only after ten
//! quiet minutes: it isn't told again each time.

mod find;
mod handlers;
pub mod model;
mod service;
mod webhook;

pub use handlers::router;
pub(crate) use service::email_on;
pub use service::AlertService;
