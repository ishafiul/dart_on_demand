//! Deploying from GitHub, without a token to create and store.
//!
//! 1. An admin makes this server's own GitHub App, once: the console sends
//!    GitHub a description of it (a manifest), and GitHub sends back a code
//!    for its keys. They're kept sealed with the master key.
//! 2. Someone signs in with GitHub through it and picks a repository for an
//!    app. GitHub says which ones they can push to, so nobody connects one
//!    that isn't theirs.
//! 3. The App opens a pull request with a workflow (see `workflow`).
//! 4. Each run of it proves which repository, branch and event it's for with
//!    a token GitHub signs (OpenID Connect), and trades that for a token for
//!    the one app that ends after an hour (`POST /v1/github/token`).
//!
//! A run for a pull request gets a token that only deploys previews, without
//! the app's data: whoever can open one could otherwise change the app
//! before anyone has looked at it. GitHub never calls this server by itself
//! (there are no webhooks), and removing the App from a repository there
//! ends its deploys.

mod client;
mod handlers;
mod jwt;
pub mod model;
mod repo;
mod service;
mod workflow;

pub use client::Hub;
pub use handlers::{router, web_router};
pub use service::GithubService;
pub(crate) use repo::drop_old_tokens;
