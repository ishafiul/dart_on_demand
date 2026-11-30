use sea_orm::{DatabaseConnection, TransactionTrait};

use super::model::{CreateUser, CreatedUser, Me, UserDto};
use super::repo;
use crate::audit::{self, Event};
use crate::auth::{token, AuthUser};
use crate::error::{ApiError, ApiResult};
use crate::login::LoginService;
use crate::teams::{self, Role};
use crate::tokens;

#[derive(Clone)]
pub struct UserService {
    db: DatabaseConnection,
    login: LoginService,
}

/// `Ada.Lovelace@Example.com` -> `ada.lovelace@example.com`, if it looks
/// like an address.
fn normalize_email(email: &str) -> Result<String, ApiError> {
    let e = email.trim().to_lowercase();
    let ok = e.len() <= 254
        && !e.contains(char::is_whitespace)
        && e.split_once('@').is_some_and(|(local, domain)| !local.is_empty() && domain.contains('.') && !domain.contains('@'));
    if ok {
        Ok(e)
    } else {
        Err(ApiError::BadRequest(format!("{email:?} is not an email address")))
    }
}

impl UserService {
    pub fn new(db: DatabaseConnection, login: LoginService) -> UserService {
        UserService { db, login }
    }

    /// A new password link for `email` (admins).
    pub async fn invite(&self, me: &AuthUser, email: &str) -> ApiResult<super::model::Invite> {
        me.require_admin()?;
        let email = normalize_email(email)?;
        let u = repo::by_email(&self.db, &email).await?.ok_or_else(|| ApiError::NotFound(format!("no account for {email}")))?;
        let setup_url = self.login.invite(u.id).await?;
        let e = Event { user_id: Some(me.id()), team_id: None, app: None, action: "user.invite", detail: email };
        audit::record(&self.db, e).await?;
        Ok(super::model::Invite { setup_url })
    }

    /// Sets a password from the server itself (`api user password`).
    pub async fn set_password(&self, email: &str, pw: &str) -> ApiResult<()> {
        let email = normalize_email(email)?;
        let u = repo::by_email(&self.db, &email).await?.ok_or_else(|| ApiError::NotFound(format!("no account for {email}")))?;
        self.login.set_password(u, pw).await
    }

    pub async fn me(&self, me: &AuthUser) -> ApiResult<Me> {
        let teams = teams::repo::for_user(&self.db, me.id()).await?;
        let scopes = me.scopes.names().into_iter().map(String::from).collect();
        Ok(Me { user: me.user.clone().into(), teams: teams.into_iter().map(Into::into).collect(), scopes })
    }

    pub async fn list(&self, me: &AuthUser) -> ApiResult<Vec<UserDto>> {
        me.require_admin()?;
        Ok(repo::all(&self.db).await?.into_iter().map(Into::into).collect())
    }

    pub async fn count(&self) -> ApiResult<u64> {
        Ok(repo::count(&self.db).await?)
    }

    /// Adds a user with a personal team and a first token. `by` is the admin
    /// doing it; None for the server's own `api user add` command.
    pub async fn create(&self, by: Option<&AuthUser>, req: CreateUser) -> ApiResult<CreatedUser> {
        if let Some(by) = by {
            by.require_admin()?;
        }
        let email = normalize_email(&req.email)?;
        let tx = self.db.begin().await?;
        if repo::by_email(&tx, &email).await?.is_some() {
            return Err(ApiError::Conflict(format!("{email} already has an account")));
        }
        let user = repo::insert(&tx, &email, req.admin).await?;
        let team = teams::repo::insert_unique(&tx, &teams::personal_name(&email)).await?;
        teams::repo::add_member(&tx, team.id, user.id, Role::Owner).await?;
        let new = token::generate();
        tokens::repo::insert(&tx, user.id, "first token", &new, None, "*").await?;
        let detail = format!("{email}{}", if req.admin { " (admin)" } else { "" });
        let event = Event { user_id: by.map(AuthUser::id), team_id: Some(team.id), app: None, action: "user.create", detail };
        audit::record(&tx, event).await?;
        tx.commit().await?;
        let setup_url = self.login.invite(user.id).await?;
        Ok(CreatedUser { user: user.into(), team: team.name, setup_url, token: new.raw })
    }
}

#[cfg(test)]
mod tests {
    use super::normalize_email;

    #[test]
    fn emails() {
        assert_eq!(normalize_email(" Ada@Example.COM ").unwrap(), "ada@example.com");
        for bad in ["ada", "@x.com", "ada@x", "a b@x.com", "a@b@x.com"] {
            assert!(normalize_email(bad).is_err(), "{bad}");
        }
    }
}
