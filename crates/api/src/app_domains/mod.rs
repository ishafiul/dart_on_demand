//! Apps' own domains, like `www.example.com`.
//!
//! 1. A team adds a domain to its app and gets two DNS records to make: one
//!    that sends visitors to this server, and a TXT record with a code.
//! 2. The check reads the TXT record ([`txt`]). Only who controls the domain
//!    can make it, so no team can take another's domain, even one that
//!    already points here. With Caddy, it also checks that the domain
//!    reaches this server.
//! 3. The app has the domain: nodes hear of it through the bucket
//!    (`store::bucket::Domains`), and Caddy may get its certificate.

mod handlers;
pub mod model;
mod service;
pub mod txt;

pub use handlers::router;
pub use service::AppDomainService;
