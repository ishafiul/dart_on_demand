//! Signing in with another service: GitHub, Google, or any OpenID Connect
//! provider, set up in the environment.
//!
//! | Var | |
//! |---|---|
//! | `API_GITHUB_CLIENT_ID`, `API_GITHUB_CLIENT_SECRET` | an OAuth app on GitHub |
//! | `API_GOOGLE_CLIENT_ID`, `API_GOOGLE_CLIENT_SECRET` | an OAuth client on Google Cloud |
//! | `API_OIDC_ISSUER`, `API_OIDC_CLIENT_ID`, `API_OIDC_CLIENT_SECRET` | any other provider |
//! | `API_OIDC_NAME` | what its button says (`SSO`) |
//!
//! Accounts stay by invite: this is another way in to one that exists. The
//! first time, it's the one with an address the provider has verified, or
//! the one signed in on the Account page; from then on the provider's id
//! for the person decides, whatever their address is.
//!
//! The flow is OAuth 2's authorization code with `state` and PKCE. The code
//! is exchanged from here, and what the provider then says about the person
//! comes from it directly over HTTPS, so no signed token has to be checked.

mod client;
mod config;
mod handlers;
pub mod model;
pub mod repo;
mod service;

pub use config::{Kind, Provider, SsoConfig};
pub use handlers::{router, web_router};
pub use service::SsoService;
