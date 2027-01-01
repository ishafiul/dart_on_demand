use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::entity::node;

#[derive(Serialize, ToSchema)]
pub struct NodeDto {
    pub name: String,
    pub created_at: DateTime<Utc>,
    /// The last time it called the deploy service.
    pub last_seen_at: Option<DateTime<Utc>>,
    /// Paused by an admin: it stops its apps and serves none until resumed.
    pub paused: bool,
    /// The node on the deploy service's own machine: it can't be paused or
    /// removed.
    pub main: bool,
    /// Whoever added it has seen its token and isn't an admin any more: give
    /// it a new one.
    pub replace_token: bool,
    /// Why the other nodes can't be connected with it, if the service knows.
    pub link_problem: Option<String>,
    /// What it said in its last report, if it reported since the deploy
    /// service started.
    pub live: Option<NodeLive>,
}

impl From<node::Model> for NodeDto {
    fn from(n: node::Model) -> NodeDto {
        NodeDto { name: n.name, created_at: n.created_at, last_seen_at: n.last_seen_at, paused: n.paused, main: n.main, replace_token: false, link_problem: None, live: None }
    }
}

/// A node's last report. Nodes report every 2 seconds.
#[derive(Serialize, ToSchema, Clone, Debug)]
pub struct NodeLive {
    pub reported_at: DateTime<Utc>,
    /// Reported in the last 15 seconds.
    pub online: bool,
    /// Its release, like `v0.4.0`; empty from older nodes.
    pub version: String,
    /// `linux-x64`, `macos-arm64`.
    pub target: String,
    pub dart: String,
    pub cores: u32,
    /// Apps it knows of, and how many of them run now.
    pub apps: u32,
    pub apps_running: u32,
    /// All its apps together; per core (200 = two cores).
    pub cpu_percent: f32,
    pub mem_bytes: u64,
    /// Whether the node itself says it's paused (it follows within seconds).
    pub paused: bool,
    /// It calls this service over plain HTTP from another machine: its
    /// token and the bucket's keys can be read on the way.
    pub plain_http: bool,
    /// Anyone can reach its apps' port: it doesn't listen on its own machine
    /// only.
    pub open_port: bool,
    /// It updates itself when told (installed with the update unit).
    pub can_update: bool,
    /// How its last update went: `updating v0.4.0`, `updated v0.4.0`, or
    /// `failed v0.4.0: <why>`.
    pub update_status: Option<String>,
    /// Its link to the other nodes; none from older nodes, and while apps are
    /// in a folder.
    pub link: Option<super::links::NodeLink>,
}

/// `PATCH /v1/nodes/{name}`.
#[derive(Deserialize, ToSchema)]
pub struct UpdateNode {
    /// Pause (stop its apps, serve none) or resume.
    pub paused: Option<bool>,
}

/// Where apps are stored, as the console shows it (never the keys).
#[derive(Serialize, ToSchema)]
pub struct StorageDto {
    /// `s3://apps`, or the folder on this server.
    pub bucket: String,
    /// The S3 endpoint, for an S3 bucket.
    pub endpoint: Option<String>,
    /// True for an S3 bucket, which nodes on other machines can share; a
    /// folder is only on this server's disk.
    pub shared: bool,
}

/// `GET /v1/node/config`: what a joining node needs to serve the apps.
#[derive(Serialize, ToSchema)]
pub struct NodeConfig {
    /// `s3://apps`.
    pub bucket: String,
    pub s3_endpoint: String,
    pub s3_region: String,
    pub s3_access_key_id: String,
    pub s3_secret_access_key: String,
    /// Where apps are reached, with `{app}`, if the server knows.
    pub apps_url: Option<String>,
}

#[derive(Deserialize, ToSchema)]
pub struct CreateNode {
    /// `eu-1`, `mac-mini`.
    pub name: String,
    /// Join over plain HTTP while the console has no HTTPS address. The
    /// bucket's keys, the node's token and app secrets then travel
    /// unencrypted: only for machines on a private network.
    #[serde(default)]
    pub allow_http: bool,
}

/// `POST /v1/nodes/{name}/token`.
#[derive(Deserialize, ToSchema)]
pub struct ReplaceToken {
    /// As in `CreateNode`.
    #[serde(default)]
    pub allow_http: bool,
}

#[derive(Serialize, ToSchema)]
pub struct CreatedNode {
    #[serde(flatten)]
    pub node: NodeDto,
    /// For the node's RUNTIME_NODE_TOKEN. Shown only now.
    pub token: String,
    /// Run on the new machine to install the node and join it. Shown only now.
    pub join_command: String,
}
