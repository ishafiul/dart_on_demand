use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use sea_orm::{DatabaseConnection, TransactionTrait};

use super::model::{CreateUser, CreatedUser, InviteRequest, Me, UserDto};
use super::repo;
use crate::audit::{self, Event};
use crate::auth::{token, AuthUser};
use crate::error::{ApiError, ApiResult};
use crate::login::LoginService;
use crate::mail::{self, Mailer};
use crate::teams::{self, Role};
use crate::tokens;

/// Invite requests per client address, and from everyone, per hour: enough
/// for people, too few to flood the admins' inbox.
const REQUESTS_PER_CLIENT: u32 = 3;
const REQUESTS_PER_HOUR: u32 = 30;
const HOUR: Duration = Duration::from_secs(3600);

/// Invite requests per client address (None: everyone), each with when its
/// hour started.
type RequestCounts = HashMap<Option<IpAddr>, (u32, Instant)>;

#[derive(Clone)]
pub struct UserService {
    db: DatabaseConnection,
    login: LoginService,
    mailer: Mailer,
    public_url: String,
    /// Invite requests lately: per client address (None: all of them),
    /// with when the count started.
    requests: Arc<Mutex<RequestCounts>>,
    /// `API_SITE_ORIGINS`: other sites whose pages may send invite requests
    /// (`https://example.com`), such as a landing page on another domain.
    site_origins: Arc<Vec<String>>,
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
    pub fn new(db: DatabaseConnection, login: LoginService, public_url: &str) -> UserService {
        UserService {
            db,
            login,
            mailer: Mailer::off(),
            public_url: public_url.trim_end_matches('/').to_string(),
            requests: Default::default(),
            site_origins: Default::default(),
        }
    }

    /// Lets pages on these origins send invite requests from the browser.
    pub fn with_site_origins(mut self, origins: Vec<String>) -> UserService {
        self.site_origins = Arc::new(origins);
        self
    }

    /// `origin`, if it's one of `API_SITE_ORIGINS`.
    pub fn site_origin<'a>(&self, origin: Option<&'a str>) -> Option<&'a str> {
        origin.filter(|o| self.site_origins.iter().any(|s| s == o))
    }

    /// Emails invite links and invite requests with this.
    pub fn with_mailer(mut self, mailer: Mailer) -> UserService {
        self.mailer = mailer;
        self
    }

    /// A new password link for `email` (admins), emailed to them when the
    /// server sends email.
    pub async fn invite(&self, me: &AuthUser, email: &str) -> ApiResult<super::model::Invite> {
        me.require_admin()?;
        let email = normalize_email(email)?;
        let u = repo::by_email(&self.db, &email).await?.ok_or_else(|| ApiError::NotFound(format!("no account for {email}")))?;
        let setup_url = self.login.invite(u.id).await?;
        let e = Event { user_id: Some(me.id()), team_id: None, app: None, action: "user.invite", detail: email.clone() };
        audit::record(&self.db, e).await?;
        let emailed = self.mailer.try_send(mail::invite_email(&email, &setup_url, &self.public_url, false)).await;
        Ok(super::model::Invite { setup_url, emailed })
    }

    /// Someone without an account asks for one: the admins get an email
    /// (`API_NOTIFY_EMAIL`, else every admin). Answers the same whether or
    /// not the address has an account, so it can't be used to find accounts.
    pub async fn request_invite(&self, req: InviteRequest, client: Option<IpAddr>) -> ApiResult<()> {
        let email = normalize_email(&req.email)?;
        // One line, no control characters: it goes into an email.
        let clean = |s: Option<String>, max: usize, one_line: bool| {
            s.map(|s| {
                s.chars()
                    .map(|c| if one_line && c.is_control() { ' ' } else { c })
                    .filter(|c| !c.is_control() || *c == '\n')
                    .take(max)
                    .collect::<String>()
                    .trim()
                    .to_string()
            })
            .filter(|s| !s.is_empty())
        };
        let name = clean(req.name, 100, true);
        let note = clean(req.note, 1000, false);
        if !self.mailer.enabled() {
            return Err(ApiError::Unavailable(
                "this server doesn't send email, so it can't pass on requests: ask its admin directly".into(),
            ));
        }
        self.count_request(client)?;
        let mut to: Vec<String> = self.mailer.notify().to_vec();
        if to.is_empty() {
            to = repo::all(&self.db).await?.into_iter().filter(|u| u.admin).map(|u| u.email).collect();
        }
        if to.is_empty() {
            return Err(ApiError::Unavailable("this server has no admin to ask yet".into()));
        }
        let mut sent = false;
        for admin in &to {
            sent |= self.mailer.try_send(mail::request_email(admin, &email, name.as_deref(), note.as_deref(), &self.public_url)).await;
        }
        if !sent {
            return Err(ApiError::Unavailable("the request couldn't be sent right now: try again later".into()));
        }
        let e = Event { user_id: None, team_id: None, app: None, action: "user.request", detail: email };
        audit::record(&self.db, e).await?;
        Ok(())
    }

    /// Counts an invite request; refused over the hourly limits.
    fn count_request(&self, client: Option<IpAddr>) -> ApiResult<()> {
        let mut m = self.requests.lock().unwrap();
        m.retain(|_, (_, since)| since.elapsed() < HOUR);
        let mut keys = vec![(None, REQUESTS_PER_HOUR)];
        if client.is_some() {
            keys.push((client, REQUESTS_PER_CLIENT));
        }
        for (key, limit) in &keys {
            if let Some((n, since)) = m.get(key) {
                if n >= limit {
                    let wait = HOUR.saturating_sub(since.elapsed()).as_secs().max(1);
                    return Err(ApiError::TooMany("too many invite requests: try again later".into(), wait));
                }
            }
        }
        for (key, _) in keys {
            m.entry(key).or_insert((0, Instant::now())).0 += 1;
        }
        Ok(())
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
        let emailed = self.mailer.try_send(mail::invite_email(&email, &setup_url, &self.public_url, true)).await;
        Ok(CreatedUser { user: user.into(), team: team.name, setup_url, token: new.raw, emailed })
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
