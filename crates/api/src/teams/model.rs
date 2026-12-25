use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::Role;
use crate::entity::team;

#[derive(Serialize, ToSchema)]
pub struct TeamDto {
    pub name: String,
    /// Your role in it.
    pub role: Role,
}

impl From<(team::Model, Role)> for TeamDto {
    fn from((t, role): (team::Model, Role)) -> TeamDto {
        TeamDto { name: t.name, role }
    }
}

#[derive(Deserialize, ToSchema)]
pub struct CreateTeam {
    /// Letters, digits, - and _.
    pub name: String,
}

#[derive(Deserialize, ToSchema)]
pub struct RenameTeam {
    /// Letters, digits, - and _.
    pub name: String,
}

/// A team as admins see it, whether they're in it or not.
#[derive(Serialize, ToSchema)]
pub struct TeamOverview {
    pub name: String,
    pub created_at: DateTime<Utc>,
    pub owners: Vec<String>,
    /// How many people are in it, owners too.
    pub members: u64,
    pub apps: Vec<TeamApp>,
}

#[derive(Serialize, ToSchema)]
pub struct TeamApp {
    /// Its id: `shop-k3f9x2`.
    pub name: String,
    /// What the team calls it: `shop`.
    pub label: String,
    /// When what's serving now was deployed; none if it's offline.
    pub live_since: Option<DateTime<Utc>>,
}

#[derive(Serialize, ToSchema)]
pub struct MemberDto {
    pub email: String,
    pub role: Role,
    pub added_at: DateTime<Utc>,
    /// Added, but not in the team until they accept.
    pub pending: bool,
}

/// A team that added you: you're in it once you accept.
#[derive(Serialize, ToSchema)]
pub struct InvitationDto {
    pub team: String,
    pub role: Role,
    pub invited_at: DateTime<Utc>,
    /// Who runs the team.
    pub owners: Vec<String>,
}

#[derive(Deserialize, ToSchema)]
pub struct AddMember {
    /// Someone who already has an account.
    pub email: String,
    #[serde(default = "member")]
    pub role: Role,
}

fn member() -> Role {
    Role::Member
}
