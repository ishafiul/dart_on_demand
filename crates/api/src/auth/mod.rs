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

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use axum::extract::{FromRequestParts, Request};
use axum::http::header::AUTHORIZATION;
use axum::http::request::Parts;
use axum::http::{HeaderValue, Method};
use axum::middleware::Next;
use axum::response::Response;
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
    /// The one team or app the token is for; None: all the user reaches.
    pub only: Option<Only>,
    /// It deploys and deletes previews, and changes nothing else.
    pub previews_only: bool,
}

/// What a token for one team or one app reaches.
#[derive(Clone, Debug, PartialEq)]
pub struct Only {
    pub team_id: i64,
    /// One app of the team, by its id.
    pub app: Option<String>,
}

impl Only {
    /// Scopes such a token can't have: they reach past a team's apps.
    pub const NEVER: [Scope; 3] = [Scope::TeamsWrite, Scope::TokensWrite, Scope::Admin];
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

    /// The token reaches this app of a team it reaches.
    pub fn reaches_app(&self, app: &str) -> bool {
        self.only.as_ref().and_then(|o| o.app.as_deref()).is_none_or(|a| a == app)
    }

    /// The token must have `scope`.
    pub fn require(&self, scope: Scope) -> Result<(), ApiError> {
        if self.previews_only && scope != Scope::AppsRead {
            return Err(ApiError::Forbidden(
                "this run can only deploy previews: the app itself is deployed by pushes to the branch it's connected to".into(),
            ));
        }
        self.require_for_previews(scope)
    }

    /// Like [`AuthUser::require`], for what a preview takes too: uploading,
    /// and deploying and deleting previews.
    pub fn require_for_previews(&self, scope: Scope) -> Result<(), ApiError> {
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
        self.is_session() || (self.only.is_none() && self.expires_at.is_none() && self.scopes == Scopes::all())
    }

    /// How you sign in is the account's own: a narrower token has no
    /// business there.
    pub fn require_own(&self) -> Result<(), ApiError> {
        if self.is_full() {
            return Ok(());
        }
        Err(ApiError::Forbidden("this needs the console, or a token with every scope that doesn't expire".into()))
    }

    /// An admin who may hold a node's token: it never expires, and opens the
    /// bucket and every app's secrets. So nothing that ends or is narrower
    /// may get one. `data:read` and `data:write` can be missing, as in `dod
    /// login`'s tokens: who deploys to every app reaches its data anyway.
    pub fn require_node_tokens(&self) -> Result<(), ApiError> {
        self.require_admin()?;
        let narrower = scope::ALL.into_iter().any(|s| !matches!(s, Scope::DataRead | Scope::DataWrite) && !self.scopes.has(s));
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
        self.user.admin && self.only.is_none() && self.scopes.has(Scope::Admin)
    }

    /// Like [`AuthUser::is_admin`]; the error says what's missing.
    pub fn require_admin(&self) -> Result<(), ApiError> {
        if !self.user.admin {
            return Err(ApiError::Forbidden("only an admin can do this".into()));
        }
        if self.only.is_some() {
            return Err(ApiError::Forbidden("this token is for one team's apps only".into()));
        }
        self.require(Scope::Admin)
    }
}

impl FromRequestParts<AppState> for AuthUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        let SignedIn(me) = SignedIn::from_request_parts(parts, state).await?;
        if me.is_session() && state.login.two_step.must_set_up(&me.user).await? {
            return Err(ApiError::TwoStepSetup);
        }
        Ok(me)
    }
}

/// Left on each request: whether its answer may name the service's version.
#[derive(Clone, Default)]
struct TellVersion(Arc<AtomicBool>);

/// Tells `dod`, once its token is known, which version the service is
/// ([`store::VERSION_HEADER`]), so it can say when it is the older one. Nobody
/// else hears it: a version tells which of its bugs are still there.
pub async fn tell_version(mut req: Request, next: Next) -> Response {
    let tell = TellVersion::default();
    req.extensions_mut().insert(tell.clone());
    let mut r = next.run(req).await;
    if tell.0.load(Ordering::Relaxed) {
        r.headers_mut().insert(store::VERSION_HEADER, HeaderValue::from_static(store::VERSION));
    }
    r
}

/// Like [`AuthUser`], also for an account that has yet to set up the
/// two-step sign-in an admin requires: only for what it needs to do that.
pub struct SignedIn(pub AuthUser);

impl FromRequestParts<AppState> for SignedIn {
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
            let me = state.tokens.authenticate(raw).await?;
            if let Some(v) = parts.extensions.get::<TellVersion>() {
                v.0.store(true, Ordering::Relaxed);
            }
            return Ok(SignedIn(me));
        }
        let raw = crate::login::session::sent(parts, state.login.secure_cookies()).ok_or(ApiError::Unauthorized)?;
        let (_, user) = state.login.session(&raw).await?.ok_or(ApiError::Unauthorized)?;
        if !matches!(parts.method, Method::GET | Method::HEAD) && !parts.headers.contains_key(CONSOLE_HEADER) {
            return Err(ApiError::Forbidden(format!("a request from the console needs the {CONSOLE_HEADER} header")));
        }
        let scopes = crate::login::LoginService::grantable(&user, Scopes::all());
        Ok(SignedIn(AuthUser { user, token_id: 0, scopes, expires_at: None, only: None, previews_only: false }))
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
