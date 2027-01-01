use chrono::{Duration, Utc};
use sea_orm::{DatabaseConnection, TransactionTrait};

use super::model::{CreateToken, CreatedToken, TokenDto};
use super::repo;
use crate::audit::{self, Event};
use crate::auth::scope::Scopes;
use crate::auth::{token, AuthUser, Only};
use crate::error::{ApiError, ApiResult};
use crate::{teams, users};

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
        let (token_id, expires_at, previews_only) = (t.id, t.expires_at, t.previews_only);
        let only = t.team_id.map(|team_id| Only { team_id, app: t.app.clone() });
        // Unknown names (from a newer version) are dropped, not granted.
        let scopes = Scopes::parse(&t.scopes).unwrap_or_else(|_| Scopes::parse("").unwrap());
        if t.last_used_at.is_none_or(|at| now - at > TOUCH_EVERY) {
            repo::touch(&self.db, t).await?;
        }
        Ok(AuthUser { user, token_id, scopes, expires_at, only, previews_only })
    }

    pub async fn list(&self, me: &AuthUser) -> ApiResult<Vec<TokenDto>> {
        let all = repo::for_user(&self.db, me.id()).await?;
        let mut out = Vec::new();
        // One for a team or app sees no others. Those of workflow runs end by
        // themselves, and with their repository.
        for t in all.into_iter().filter(|t| t.id == me.token_id || (me.only.is_none() && t.github_repo_id.is_none())) {
            out.push(self.dto(t, me).await?);
        }
        Ok(out)
    }

    async fn dto(&self, t: crate::entity::token::Model, me: &AuthUser) -> ApiResult<TokenDto> {
        let team = match t.team_id {
            Some(id) => teams::repo::by_id(&self.db, id).await?.map(|t| t.name),
            None => None,
        };
        Ok(TokenDto::from(t, team, me.token_id))
    }

    pub async fn create(&self, me: &AuthUser, req: CreateToken, only: Option<Only>) -> ApiResult<CreatedToken> {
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
                if let Some(s) = Only::NEVER.into_iter().find(|s| only.is_some() && asked.has(*s)) {
                    return Err(ApiError::BadRequest(format!("a token for one team or app can't have {s}")));
                }
                asked
            }
            None if only.is_some() => Only::NEVER.into_iter().fold(me.scopes.clone(), Scopes::without),
            None => me.scopes.clone(),
        };
        let new = token::generate();
        // In one transaction with a look at the caller's token: made as that
        // one is revoked, it would be left behind.
        let tx = self.db.begin().await?;
        let parent = (!me.is_session()).then_some(me.token_id);
        let t = repo::insert(&tx, me.id(), name, &new, expires, &scopes.to_text(), parent, only).await?;
        let mut detail = format!("{} ({})", t.name, t.prefix);
        if let Some(app) = &t.app {
            detail.push_str(&format!(", only for {app}"));
        } else if t.team_id.is_some() {
            detail.push_str(", only for the team");
        }
        if let Some(id) = parent {
            let by = repo::by_id(&tx, id).await?.ok_or(ApiError::Unauthorized)?;
            detail.push_str(&format!(", made with {} ({})", by.name, by.prefix));
        }
        audit::record(&tx, Event { user_id: Some(me.id()), team_id: t.team_id, app: None, action: "token.create", detail })
            .await?;
        tx.commit().await?;
        Ok(CreatedToken { token: new.raw, info: self.dto(t, me).await? })
    }

    /// A token for an account, with every scope: only for code on the server
    /// itself (tests).
    pub async fn issue(&self, user_id: i64, name: &str) -> ApiResult<String> {
        let new = token::generate();
        repo::insert(&self.db, user_id, name, &new, None, "*", None, None).await?;
        Ok(new.raw)
    }

    /// Revokes a token and the tokens made with it: whoever had it may have
    /// made one to keep.
    pub async fn revoke(&self, me: &AuthUser, id: i64) -> ApiResult<()> {
        let tx = self.db.begin().await?;
        let team_id = repo::by_id(&tx, id).await?.and_then(|t| t.team_id);
        let n = repo::delete(&tx, me.id(), id).await?;
        let detail = match n {
            0 => return Err(ApiError::NotFound(format!("you have no token {id}"))),
            1 => id.to_string(),
            n => format!("{id}, and {} made with it", n - 1),
        };
        audit::record(&tx, Event { user_id: Some(me.id()), team_id, app: None, action: "token.revoke", detail })
            .await?;
        tx.commit().await?;
        Ok(())
    }
}
