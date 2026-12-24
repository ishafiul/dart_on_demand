use chrono::{Duration, Utc};
use sea_orm::DatabaseConnection;

use super::model::{CreateToken, CreatedToken, TokenDto};
use super::repo;
use crate::audit::{self, Event};
use crate::auth::scope::Scopes;
use crate::auth::{token, AuthUser};
use crate::error::{ApiError, ApiResult};
use crate::users;

/// `last_used_at` is written at most this often per token.
const TOUCH_EVERY: Duration = Duration::minutes(1);

#[derive(Clone)]
pub struct TokenService {
    db: DatabaseConnection,
}

impl TokenService {
    pub fn new(db: DatabaseConnection) -> TokenService {
        TokenService { db }
    }

    /// The user a raw token belongs to, if it is valid.
    pub async fn authenticate(&self, raw: &str) -> ApiResult<AuthUser> {
        if !raw.starts_with(token::PREFIX) {
            return Err(ApiError::Unauthorized);
        }
        let t = repo::by_hash(&self.db, &token::hash(raw)).await?.ok_or(ApiError::Unauthorized)?;
        let now = Utc::now();
        if t.expires_at.is_some_and(|e| e <= now) {
            return Err(ApiError::Unauthorized);
        }
        let user = users::repo::by_id(&self.db, t.user_id).await?.ok_or(ApiError::Unauthorized)?;
        let (token_id, expires_at) = (t.id, t.expires_at);
        // Unknown names (from a newer version) are dropped, not granted.
        let scopes = Scopes::parse(&t.scopes).unwrap_or_else(|_| Scopes::parse("").unwrap());
        if t.last_used_at.is_none_or(|at| now - at > TOUCH_EVERY) {
            repo::touch(&self.db, t).await?;
        }
        Ok(AuthUser { user, token_id, scopes, expires_at })
    }

    pub async fn list(&self, me: &AuthUser) -> ApiResult<Vec<TokenDto>> {
        let all = repo::for_user(&self.db, me.id()).await?;
        Ok(all.into_iter().map(|t| TokenDto::from(t, me.token_id)).collect())
    }

    pub async fn create(&self, me: &AuthUser, req: CreateToken) -> ApiResult<CreatedToken> {
        let name = req.name.trim();
        if name.is_empty() || name.len() > 64 {
            return Err(ApiError::BadRequest("name: 1 to 64 characters".into()));
        }
        let expires = match req.expires_in_days {
            Some(0) => return Err(ApiError::BadRequest("expires_in_days: at least 1".into())),
            Some(d) => Some(
                Duration::try_days(d.into())
                    .and_then(|d| Utc::now().checked_add_signed(d))
                    .ok_or_else(|| ApiError::BadRequest("expires_in_days: too many".into()))?,
            ),
            // Never later than the calling token.
            None => me.expires_at,
        };
        if me.expires_at.is_some_and(|mine| expires.is_none_or(|e| e > mine)) {
            return Err(ApiError::Forbidden("a token can't outlive the token that makes it: ask for fewer days".into()));
        }
        let scopes = match &req.scopes {
            Some(s) => {
                let asked = Scopes::parse(s).map_err(ApiError::BadRequest)?;
                let ok = asked.within(&me.scopes);
                if ok != asked {
                    return Err(ApiError::Forbidden("a token can't get scopes the calling token doesn't have".into()));
                }
                asked
            }
            None => me.scopes.clone(),
        };
        let new = token::generate();
        let t = repo::insert(&self.db, me.id(), name, &new, expires, &scopes.to_text()).await?;
        let detail = format!("{} ({})", t.name, t.prefix);
        audit::record(&self.db, Event { user_id: Some(me.id()), team_id: None, app: None, action: "token.create", detail })
            .await?;
        Ok(CreatedToken { token: new.raw, info: TokenDto::from(t, me.token_id) })
    }

    /// A token for an account, with every scope: only for code on the server
    /// itself (tests).
    pub async fn issue(&self, user_id: i64, name: &str) -> ApiResult<String> {
        let new = token::generate();
        repo::insert(&self.db, user_id, name, &new, None, "*").await?;
        Ok(new.raw)
    }

    pub async fn revoke(&self, me: &AuthUser, id: i64) -> ApiResult<()> {
        if !repo::delete(&self.db, me.id(), id).await? {
            return Err(ApiError::NotFound(format!("you have no token {id}")));
        }
        let detail = id.to_string();
        audit::record(&self.db, Event { user_id: Some(me.id()), team_id: None, app: None, action: "token.revoke", detail })
            .await?;
        Ok(())
    }
}
