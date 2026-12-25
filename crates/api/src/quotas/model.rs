use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::entity::team_quota;

/// Limits for all of a team together. Null: the default for teams (or, in
/// the default itself, no limit); -1: no limit.
#[derive(Serialize, Deserialize, ToSchema, Clone, Debug, Default, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Quota {
    #[serde(default)]
    pub apps: Option<i64>,
    /// The memory limits of its live apps added up, one copy of each.
    #[serde(default)]
    pub memory_mb: Option<i64>,
    /// Builds, static files and native libraries that its versions use or
    /// that were just uploaded.
    #[serde(default)]
    pub builds_mb: Option<i64>,
    /// KV, durable objects and queues.
    #[serde(default)]
    pub stored_mb: Option<i64>,
    /// KV and durable object writes in a calendar month (UTC).
    #[serde(default)]
    pub kv_writes: Option<i64>,
}

impl From<team_quota::Model> for Quota {
    fn from(m: team_quota::Model) -> Quota {
        Quota { apps: m.apps, memory_mb: m.memory_mb, builds_mb: m.builds_mb, stored_mb: m.stored_mb, kv_writes: m.kv_writes }
    }
}

impl Quota {
    /// What counts: its own, else the default's. No limit is null here.
    pub fn over(&self, default: &Quota) -> Quota {
        let pick = |own: Option<i64>, default: Option<i64>| own.or(default).filter(|n| *n >= 0);
        Quota {
            apps: pick(self.apps, default.apps),
            memory_mb: pick(self.memory_mb, default.memory_mb),
            builds_mb: pick(self.builds_mb, default.builds_mb),
            stored_mb: pick(self.stored_mb, default.stored_mb),
            kv_writes: pick(self.kv_writes, default.kv_writes),
        }
    }

    /// Each value, by name.
    pub fn fields(&self) -> [(&'static str, Option<i64>); 5] {
        [
            ("apps", self.apps),
            ("memory_mb", self.memory_mb),
            ("builds_mb", self.builds_mb),
            ("stored_mb", self.stored_mb),
            ("kv_writes", self.kv_writes),
        ]
    }
}

/// What a team uses now.
#[derive(Serialize, ToSchema, Clone, Debug, Default, PartialEq)]
pub struct Used {
    pub apps: i64,
    pub memory_bytes: i64,
    pub builds_bytes: i64,
    pub stored_bytes: i64,
    pub kv_writes: i64,
}

#[derive(Serialize, ToSchema)]
pub struct TeamQuota {
    pub team: String,
    /// Set for this team.
    pub own: Quota,
    /// What counts for it, with the default; null is no limit.
    pub limits: Quota,
    pub used: Used,
}

/// `GET /v1/quotas`.
#[derive(Serialize, ToSchema)]
pub struct QuotasDto {
    /// For teams without their own.
    pub default: Quota,
    /// Every team, by name.
    pub teams: Vec<TeamQuota>,
}
