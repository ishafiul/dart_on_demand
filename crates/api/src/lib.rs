//! The deploy service. `dod` talks to it with a token; it alone holds the
//! bucket's keys and writes deploys into the bucket, which runtime nodes
//! poll. Each feature (users, tokens, teams, apps) has its handlers (HTTP),
//! service (rules and permissions) and repo (database).

pub mod alerts;
pub mod app;
pub mod app_domains;
pub mod apps;
pub mod audit;
pub mod auth;
pub mod backup;
pub mod browser;
pub mod changes;
pub mod cleanup;
pub mod config;
pub mod db;
pub mod domains;
pub mod drains;
pub mod entity;
pub mod error;
pub mod cron;
pub mod github;
pub mod kv;
pub mod live;
pub mod login;
pub mod mail;
pub mod main_server;
pub mod metrics;
pub mod nodes;
pub mod outbound;
pub mod previews;
pub mod queues;
pub mod quotas;
pub mod secrets;
pub mod serve;
pub mod settings;
pub mod setup;
pub mod site;
pub mod sso;
pub mod state;
pub mod teams;
pub mod tokens;
pub mod two_step;
pub mod updates;
pub mod users;
pub mod work;
