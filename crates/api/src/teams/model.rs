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

#[derive(Serialize, ToSchema)]
pub struct MemberDto {
    pub email: String,
    pub role: Role,
    pub added_at: DateTime<Utc>,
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
