//! Browser login for `dod login`, the way `wrangler login` works.
//!
//! 1. `dod login` listens on a loopback port and opens
//!    `/oauth/authorize?...` with a PKCE challenge, a `state`, the scopes it
//!    wants and its machine's name.
//! 2. The user signs in on the service's page (email and password, set from
//!    an invite link), then sees what `dod` asks for and allows or denies it.
//! 3. Allow redirects the browser to `dod`'s loopback address with a
//!    one-time code; `dod` sends it with the PKCE verifier to
//!    `/oauth/token` and gets an API token with the approved scopes.
//!
//! OAuth 2.0 authorization code flow with PKCE (RFC 7636) and a loopback
//! redirect (RFC 8252). The code is useless without the verifier, which
//! never leaves the CLI; the redirect can only go to this machine.

mod handlers;
pub mod model;
pub(crate) mod pages;
pub mod repo;
mod service;
pub mod throttle;
pub(crate) mod session;

pub(crate) use handlers::{safe_next, with_cookie};
pub use handlers::{consent_router, console_router, oauth_router, web_router};
pub(crate) use service::random_hex;
pub use service::{Keep, LoginService, Tokens, CLIENT_ID};
