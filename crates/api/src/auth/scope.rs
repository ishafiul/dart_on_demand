//! What a token may do. A browser login asks for scopes and the user
//! approves them on the consent page; every route checks the one it needs.
//!
//! Reading your own account and teams needs no scope. A token's scopes are
//! stored as text (`apps:read apps:deploy`); `*` means all of them, as for
//! tokens made before scopes existed and each account's first token.

use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Scope {
    AppsRead,
    DataRead,
    DataWrite,
    AppsDeploy,
    EnvWrite,
    TeamsWrite,
    TokensWrite,
    Admin,
}

pub const ALL: [Scope; 8] =
    [Scope::AppsRead, Scope::DataRead, Scope::DataWrite, Scope::AppsDeploy, Scope::EnvWrite, Scope::TeamsWrite, Scope::TokensWrite, Scope::Admin];

impl Scope {
    pub fn as_str(self) -> &'static str {
        match self {
            Scope::AppsRead => "apps:read",
            Scope::DataRead => "data:read",
            Scope::DataWrite => "data:write",
            Scope::AppsDeploy => "apps:deploy",
            Scope::EnvWrite => "env:write",
            Scope::TeamsWrite => "teams:write",
            Scope::TokensWrite => "tokens:write",
            Scope::Admin => "admin",
        }
    }

    pub fn parse(s: &str) -> Option<Scope> {
        ALL.into_iter().find(|x| x.as_str() == s)
    }

    /// For the consent page.
    pub fn describe(self) -> &'static str {
        match self {
            Scope::AppsRead => "See your teams' apps, versions, history and env variable names",
            Scope::DataRead => "Read what your teams' apps store (keys and values, queue messages), their request logs and what they print",
            Scope::DataWrite => "Change what your teams' apps store, and run or pause their cron jobs",
            Scope::AppsDeploy => "Upload builds, deploy, roll back, take apps offline and delete what they stored",
            Scope::EnvWrite => "Set and remove app env variables and secrets",
            Scope::TeamsWrite => "Create teams and manage their members",
            Scope::TokensWrite => "Create and revoke your API tokens",
            Scope::Admin => "Administer the service: accounts and nodes",
        }
    }
}

impl fmt::Display for Scope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A set of scopes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scopes(Vec<Scope>);

impl Scopes {
    pub fn all() -> Scopes {
        Scopes(ALL.to_vec())
    }

    /// `apps:read apps:deploy`, or `*`. Unknown names are an error.
    pub fn parse(s: &str) -> Result<Scopes, String> {
        let s = s.trim();
        if s == "*" {
            return Ok(Scopes::all());
        }
        let mut v = Vec::new();
        for part in s.split([' ', ',']).filter(|p| !p.is_empty()) {
            let scope = Scope::parse(part).ok_or_else(|| format!("unknown scope {part:?}"))?;
            if !v.contains(&scope) {
                v.push(scope);
            }
        }
        v.sort();
        Ok(Scopes(v))
    }

    /// As stored and sent: `*` when it's everything.
    pub fn to_text(&self) -> String {
        if self.0.len() == ALL.len() {
            "*".into()
        } else {
            self.names().join(" ")
        }
    }

    pub fn names(&self) -> Vec<&'static str> {
        self.0.iter().map(|s| s.as_str()).collect()
    }

    pub fn has(&self, s: Scope) -> bool {
        self.0.contains(&s)
    }

    pub fn iter(&self) -> impl Iterator<Item = Scope> + '_ {
        self.0.iter().copied()
    }

    pub fn without(mut self, s: Scope) -> Scopes {
        self.0.retain(|x| *x != s);
        self
    }

    /// Only the scopes both have.
    pub fn within(&self, other: &Scopes) -> Scopes {
        Scopes(self.0.iter().copied().filter(|s| other.has(*s)).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_print() {
        let s = Scopes::parse("apps:deploy apps:read,apps:read").unwrap();
        assert_eq!(s.to_text(), "apps:read apps:deploy");
        assert_eq!(Scopes::parse("*").unwrap(), Scopes::all());
        assert_eq!(Scopes::all().to_text(), "*");
        assert!(Scopes::parse("apps:everything").is_err());
        assert!(!Scopes::all().without(Scope::Admin).has(Scope::Admin));
        assert_eq!(Scopes::parse("").unwrap().to_text(), "");
    }
}
