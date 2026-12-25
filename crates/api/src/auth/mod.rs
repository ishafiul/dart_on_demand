//! Who is calling: [`AuthUser`] reads `Authorization: Bearer <token>`, or
//! the console's session cookie. A handler that takes an `AuthUser`
//! argument only runs for a valid token or session.
//!
//! A cookie is sent by the browser on its own, so a request that changes
//! something must also carry the `x-dod-console` header. Another site can't
//! add it: the API allows no cross-origin requests, so the browser's
//! preflight fails.

pub mod password;
pub mod scope;
pub mod token;

use axum::extract::FromRequestParts;
use axum::http::header::AUTHORIZATION;
use axum::http::request::Parts;
use axum::http::Method;
use chrono::{DateTime, Utc};

use self::scope::{Scope, Scopes};
use crate::entity::{node, user};
use crate::error::ApiError;
use crate::state::AppState;

/// The signed-in user, the token they used, and what it may do.
#[derive(Clone, Debug)]
pub struct AuthUser {
    pub user: user::Model,
    /// The token's id; 0 for a console session.
    pub token_id: i64,
    pub scopes: Scopes,
    /// When the token stops working; None for never, and for a session.
    pub expires_at: Option<DateTime<Utc>>,
}

/// Header a console request that changes something must carry.
pub const CONSOLE_HEADER: &str = "x-dod-console";

impl AuthUser {
    pub fn id(&self) -> i64 {
        self.user.id
    }

    /// Signed in with the console's session cookie, not a token.
    pub fn is_session(&self) -> bool {
        self.token_id == 0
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

    /// Nothing here is narrower than signing in: a console session, or a
    /// token with every scope and no end.
    pub fn is_full(&self) -> bool {
        self.is_session() || (self.expires_at.is_none() && self.scopes == Scopes::all())
    }

    /// An admin who may hold a node's token: it never expires, and opens the
    /// bucket and every app's secrets. So nothing that ends or is narrower
    /// may get one. `data:read` can be missing, as in `dod login`'s tokens:
    /// who deploys to every app can read what they store anyway.
    pub fn require_node_tokens(&self) -> Result<(), ApiError> {
        self.require_admin()?;
        let narrower = scope::ALL.into_iter().any(|s| s != Scope::DataRead && !self.scopes.has(s));
        if !self.is_session() && (narrower || self.expires_at.is_some()) {
            return Err(ApiError::Forbidden(
                "a node's token never expires and opens every app: getting one takes the console's Fleet page, or a token \
                 from `dod login` as an admin"
                    .into(),
            ));
        }
        Ok(())
    }

    /// An admin, with a token allowed to act as one.
    pub fn is_admin(&self) -> bool {
        self.user.admin && self.scopes.has(Scope::Admin)
    }

    /// Like [`AuthUser::is_admin`]; the error says what's missing.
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
        let bearer = parts
            .headers
            .get(AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .map(str::trim)
            .filter(|t| !t.is_empty());
        if let Some(raw) = bearer {
            return state.tokens.authenticate(raw).await;
        }
        let raw = crate::login::session::sent(parts, state.login.secure_cookies()).ok_or(ApiError::Unauthorized)?;
        let (_, user) = state.login.session(&raw).await?.ok_or(ApiError::Unauthorized)?;
        if !matches!(parts.method, Method::GET | Method::HEAD) && !parts.headers.contains_key(CONSOLE_HEADER) {
            return Err(ApiError::Forbidden(format!("a request from the console needs the {CONSOLE_HEADER} header")));
        }
        let scopes = crate::login::LoginService::grantable(&user, Scopes::all());
        Ok(AuthUser { user, token_id: 0, scopes, expires_at: None })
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
