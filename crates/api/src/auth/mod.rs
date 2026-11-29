//! Who is calling: [`AuthUser`] reads `Authorization: Bearer <token>`.
//! A handler that takes an `AuthUser` argument only runs for a valid token.

pub mod password;
pub mod scope;
pub mod token;

use axum::extract::FromRequestParts;
use axum::http::header::AUTHORIZATION;
use axum::http::request::Parts;

use self::scope::{Scope, Scopes};
use crate::entity::{node, user};
use crate::error::ApiError;
use crate::state::AppState;

/// The signed-in user, the token they used, and what it may do.
#[derive(Clone, Debug)]
pub struct AuthUser {
    pub user: user::Model,
    pub token_id: i64,
    pub scopes: Scopes,
}

impl AuthUser {
    pub fn id(&self) -> i64 {
        self.user.id
    }

    /// The token must have `scope`.
    pub fn require(&self, scope: Scope) -> Result<(), ApiError> {
        if self.scopes.has(scope) {
            Ok(())
        } else {
            Err(ApiError::Forbidden(format!(
                "this token can't do that: it needs the {scope} scope (sign in again with `dod login`)"
            )))
        }
    }

    /// An admin, with a token allowed to act as one.
    pub fn require_admin(&self) -> Result<(), ApiError> {
        if !self.user.admin {
            return Err(ApiError::Forbidden("only an admin can do this".into()));
        }
        self.require(Scope::Admin)
    }
}

impl FromRequestParts<AppState> for AuthUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        let raw = parts
            .headers
            .get(AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .ok_or(ApiError::Unauthorized)?;
        state.tokens.authenticate(raw).await
    }
}

/// A runtime node, by its node token (`dodn_...`, from `api node add`).
/// Nodes can only fetch the env of the apps they start.
#[derive(Clone, Debug)]
pub struct AuthNode {
    pub node: node::Model,
}

impl FromRequestParts<AppState> for AuthNode {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        let raw = parts
            .headers
            .get(AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .map(str::trim)
            .ok_or(ApiError::Unauthorized)?;
        state.nodes.authenticate(raw).await
    }
}
