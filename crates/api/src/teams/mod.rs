//! Teams own apps and builds. Owners manage members; members deploy.
//! Admins act as owners of every team.

mod handlers;
pub mod model;
pub mod repo;
mod service;

pub use handlers::router;
pub use service::TeamService;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Member,
    Owner,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Owner => "owner",
            Role::Member => "member",
        }
    }

    pub fn parse(s: &str) -> Role {
        if s == "owner" {
            Role::Owner
        } else {
            Role::Member
        }
    }
}

/// A personal team's name: `ada.lovelace@example.com` -> `ada-lovelace`.
pub fn personal_name(email: &str) -> String {
    let local = email.split('@').next().unwrap_or_default();
    let mut name: String = local.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    name = name.trim_matches('-').chars().take(48).collect();
    if name.is_empty() {
        "team".into()
    } else {
        name
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn personal_names() {
        assert_eq!(super::personal_name("ada.lovelace@example.com"), "ada-lovelace");
        assert_eq!(super::personal_name("__@x.com"), "team");
    }
}
