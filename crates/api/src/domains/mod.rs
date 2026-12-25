//! Domains and HTTPS, set by an admin in the console.
//!
//! On a server from the installer, Caddy serves ports 80 and 443 and the
//! service configures it ([`caddy`]). Until a domain is set, the console is
//! at the server's IP over plain HTTP, and apps at `<app>.<ip>.sslip.io`.
//! An admin then sets:
//!
//! - **the console's domain** (`deploy.example.com`): Caddy gets its
//!   certificate, the service checks that HTTPS works, and then serves the
//!   console there (invite links, cookies and the join command follow) and
//!   sends the IP's visitors there;
//! - **the apps' domain** (`example.com`): each app is `<app>.example.com`,
//!   with a certificate got the first time someone visits it. Caddy asks the
//!   service first (`/caddy/ask`), so it only gets them for apps that exist.
//!
//! Before saving a new name, the service checks it reaches this server: it
//! asks `http://<name>/.well-known/dod-check/<token>`, which only it answers.

pub mod caddy;
pub mod certificate;
mod handlers;
pub mod model;
mod service;

pub use handlers::{router, web_router};
pub use service::{normalize_domain, DomainConfig, DomainService};
