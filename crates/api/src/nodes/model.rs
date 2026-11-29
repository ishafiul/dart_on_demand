use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::entity::node;

#[derive(Serialize, ToSchema)]
pub struct NodeDto {
    pub name: String,
    pub created_at: DateTime<Utc>,
    /// The last time it fetched secrets.
    pub last_seen_at: Option<DateTime<Utc>>,
}

impl From<node::Model> for NodeDto {
    fn from(n: node::Model) -> NodeDto {
        NodeDto { name: n.name, created_at: n.created_at, last_seen_at: n.last_seen_at }
    }
}

#[derive(Deserialize, ToSchema)]
pub struct CreateNode {
    /// `eu-1`, `mac-mini`.
    pub name: String,
}

#[derive(Serialize, ToSchema)]
pub struct CreatedNode {
    #[serde(flatten)]
    pub node: NodeDto,
    /// For the node's RUNTIME_NODE_TOKEN. Shown only now.
    pub token: String,
}
