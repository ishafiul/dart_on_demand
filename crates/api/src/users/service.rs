use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use sea_orm::{DatabaseConnection, TransactionTrait};

use super::model::{Account, ChangePassword, CreateUser, CreatedUser, InviteRequest, Me, UpdateUser};
use super::repo;
use crate::audit::{self, Event};
use crate::auth::{password, AuthUser};
use crate::entity::user;
use crate::error::{ApiError, ApiResult};
use crate::login::throttle::client_key;
use crate::login::{Keep, LoginService, Tokens};
use crate::mail::{self, Mailer};
use crate::teams::{self, Role};
use crate::{login, nodes, two_step};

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
    /// Invite requests lately: per client address (None: all of them),
    /// with when the count started.
    requests: Arc<Mutex<RequestCounts>>,
    /// `API_SITE_ORIGINS`: other sites whose pages may send invite requests
    /// (`https://example.com`), such as a landing page on another domain.
    site_origins: Arc<Vec<String>>,
}

/// Whoever opens an admin's password link is signed in as them, with every
/// scope and no end: a narrower token mustn't be able to get there.
fn require_full(me: &AuthUser) -> ApiResult<()> {
    if me.is_full() {
        return Ok(());
    }
    Err(ApiError::Forbidden(
        "making an admin, or a password link for one, needs the console, or a token with every scope that doesn't expire".into(),
    ))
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
        UserService {
            db,
            login,
            mailer: Mailer::off(),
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
        if u.admin {
            require_full(me)?;
        }
        let setup_url = self.login.invite(u.id, Some(me.id())).await?;
        let e = Event { user_id: Some(me.id()), team_id: None, app: None, action: "user.invite", detail: email.clone() };
        audit::record(&self.db, e).await?;
        let emailed = self.mailer.try_send(mail::invite_email(&email, &setup_url, &self.login.site.public_url(), false)).await;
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
            sent |= self.mailer.try_send(mail::request_email(admin, &email, name.as_deref(), note.as_deref(), &self.login.site.public_url())).await;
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
        let client = client.map(client_key);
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

    /// Changes your own password; the current one must be right (and
    /// wrong guesses count as failed sign-ins). Every other session ends;
    /// `session` is the cookie of this one.
    pub async fn change_password(&self, me: &AuthUser, req: ChangePassword, session: Option<&str>, client: Option<IpAddr>) -> ApiResult<()> {
        password::check(&req.new).map_err(ApiError::BadRequest)?;
        let u = match self.login.password_login(&me.user.email, &req.current, client).await {
            Err(ApiError::Unauthorized) => return Err(ApiError::BadRequest("your current password isn't right".into())),
            r => r?,
        };
        let tokens = if req.revoke_tokens { Tokens::Only(me.token_id) } else { Tokens::All };
        self.login.set_password(u, &req.new, Keep { session, tokens }).await
    }

    pub async fn me(&self, me: &AuthUser) -> ApiResult<Me> {
        let mut teams = teams::repo::for_user(&self.db, me.id()).await?;
        teams.retain(|(t, _)| me.only.as_ref().is_none_or(|o| o.team_id == t.id));
        let scopes = me.scopes.names().into_iter().map(String::from).collect();
        let two_step_setup = self.login.two_step.must_set_up(&me.user).await?;
        Ok(Me { two_step_setup, user: me.user.clone().into(), teams: teams.into_iter().map(Into::into).collect(), scopes })
    }

    pub async fn list(&self, me: &AuthUser) -> ApiResult<Vec<Account>> {
        me.require_admin()?;
        let teams = teams::repo::all_memberships(&self.db).await?;
        let nodes = nodes::repo::all(&self.db).await?;
        let two_step = two_step::repo::users(&self.db).await?;
        Ok(repo::all(&self.db)
            .await?
            .into_iter()
            .map(|u| Account {
                has_password: u.password_hash.is_some(),
                two_step: two_step.contains(&u.id),
                teams: teams.iter().filter(|(id, _)| *id == u.id).map(|(_, t)| t.clone()).collect(),
                nodes: nodes.iter().filter(|n| n.created_by == Some(u.id)).map(|n| n.name.clone()).collect(),
                user: u.into(),
            })
            .collect())
    }

    async fn find(&self, email: &str) -> ApiResult<user::Model> {
        let email = normalize_email(email)?;
        repo::by_email(&self.db, &email).await?.ok_or_else(|| ApiError::NotFound(format!("no account for {email}")))
    }

    /// Makes someone an admin, or not (admins). There's always one admin
    /// left. Who stops being one loses the password links they made; the
    /// tokens of nodes they added stay in use, and the Fleet page says so.
    pub async fn update(&self, me: &AuthUser, email: &str, req: UpdateUser) -> ApiResult<Account> {
        me.require_admin()?;
        let u = self.find(email).await?;
        let tx = self.db.begin().await?;
        if let Some(admin) = req.admin.filter(|a| *a != u.admin) {
            if !admin && repo::admins(&tx).await? <= 1 {
                return Err(ApiError::Conflict(format!("{} is the only admin: make someone else an admin first", u.email)));
            }
            if admin {
                require_full(me)?;
            } else {
                login::repo::delete_invites_by(&tx, u.id).await?;
            }
            repo::set_admin(&tx, u.id, admin).await?;
            let detail = format!("{} {}", u.email, if admin { "is an admin" } else { "is no longer an admin" });
            audit::record(&tx, Event { user_id: Some(me.id()), team_id: None, app: None, action: "user.admin", detail }).await?;
        }
        tx.commit().await?;
        self.list(me).await?.into_iter().find(|a| a.user.id == u.id).ok_or_else(|| ApiError::NotFound(format!("no account for {email}")))
    }

    /// Turns off someone's two-step sign-in (admins), who lost their app and
    /// their recovery codes. They then sign in with their password only.
    pub async fn reset_two_step(&self, me: &AuthUser, email: &str) -> ApiResult<()> {
        me.require_admin()?;
        let u = self.find(email).await?;
        if u.id == me.id() {
            return Err(ApiError::Conflict("turn off your own on your Account page".into()));
        }
        if u.admin && !me.is_full() {
            return Err(ApiError::Forbidden(
                "turning it off for an admin needs the console, or a token with every scope that doesn't expire".into(),
            ));
        }
        if self.login.two_step.on(u.id).await?.is_none() {
            return Err(ApiError::Conflict(format!("two-step sign-in is off for {}", u.email)));
        }
        self.login.two_step.turn_off(&u, Some(me.id())).await
    }

    /// A way back in for someone nobody else can help, such as the only
    /// admin: turns off their two-step sign-in and returns a link to set a
    /// new password. Only from the server itself.
    pub async fn recover(&self, email: &str) -> ApiResult<String> {
        let u = self.find(email).await?;
        if self.login.two_step.on(u.id).await?.is_some() {
            self.login.two_step.turn_off(&u, None).await?;
        }
        let e = Event { user_id: None, team_id: None, app: None, action: "user.invite", detail: u.email.clone() };
        audit::record(&self.db, e).await?;
        self.login.invite(u.id, None).await
    }

    /// Removes an account (admins), with its tokens and sessions. Refused
    /// while it's the last owner of a team someone else is in, or the only
    /// member of a team that still has apps: those would be left with no
    /// one to run them. Its teams with nothing left in them go too.
    pub async fn delete(&self, me: &AuthUser, email: &str) -> ApiResult<()> {
        me.require_admin()?;
        let u = self.find(email).await?;
        if u.id == me.id() {
            return Err(ApiError::Conflict("you can't remove your own account: ask another admin".into()));
        }
        let tx = self.db.begin().await?;
        let theirs = teams::repo::for_user(&tx, u.id).await?;
        for (t, role) in &theirs {
            let members = teams::repo::member_count(&tx, t.id).await?;
            if members > 1 && *role == Role::Owner && teams::repo::owners(&tx, t.id).await? <= 1 {
                return Err(ApiError::Conflict(format!(
                    "{} is the only owner of team {}: make someone else an owner first",
                    u.email, t.name
                )));
            }
            if members == 1 {
                let apps = teams::repo::app_names(&tx, t.id).await?;
                if !apps.is_empty() {
                    return Err(ApiError::Conflict(format!(
                        "{} is the only one in team {}, which still has apps ({}): add someone to it, or remove the apps first",
                        u.email,
                        t.name,
                        apps.join(", ")
                    )));
                }
            }
        }
        if u.admin {
            login::repo::delete_invites_by(&tx, u.id).await?;
        }
        repo::delete(&tx, u.id).await?;
        for (t, _) in &theirs {
            teams::repo::delete_if_unused(&tx, t.id).await?;
        }
        audit::record(&tx, Event { user_id: Some(me.id()), team_id: None, app: None, action: "user.delete", detail: u.email })
            .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn count(&self) -> ApiResult<u64> {
        Ok(repo::count(&self.db).await?)
    }

    /// The first admin, from the first-run page: only while there are no
    /// accounts. They can sign in at once with this password.
    pub async fn first_admin(&self, email: &str, pw: &str) -> ApiResult<user::Model> {
        password::check(pw).map_err(ApiError::BadRequest)?;
        let email = normalize_email(email)?;
        let tx = self.db.begin().await?;
        if repo::count(&tx).await? > 0 {
            return Err(ApiError::Conflict("this server is already set up: sign in instead".into()));
        }
        let (user, team) = insert_account(&tx, &email, true).await?;
        let detail = format!("{email} (admin, first run)");
        audit::record(&tx, Event { user_id: Some(user.id), team_id: Some(team.id), app: None, action: "user.create", detail })
            .await?;
        tx.commit().await?;
        self.login.set_password(user.clone(), pw, Keep { session: None, tokens: Tokens::All }).await?;
        repo::by_id(&self.db, user.id).await?.ok_or_else(|| ApiError::Internal("the new admin is gone".into()))
    }

    /// Adds a user with a personal team, and a link to set their password. `by` is the admin
    /// doing it; None in tests and server-side setup.
    pub async fn create(&self, by: Option<&AuthUser>, req: CreateUser) -> ApiResult<CreatedUser> {
        if let Some(by) = by {
            by.require_admin()?;
            if req.admin {
                require_full(by)?;
            }
        }
        let email = normalize_email(&req.email)?;
        let tx = self.db.begin().await?;
        let (user, team) = insert_account(&tx, &email, req.admin).await?;
        let detail = format!("{email}{}", if req.admin { " (admin)" } else { "" });
        let event = Event { user_id: by.map(AuthUser::id), team_id: Some(team.id), app: None, action: "user.create", detail };
        audit::record(&tx, event).await?;
        tx.commit().await?;
        let setup_url = self.login.invite(user.id, by.map(AuthUser::id)).await?;
        let emailed = self.mailer.try_send(mail::invite_email(&email, &setup_url, &self.login.site.public_url(), true)).await;
        Ok(CreatedUser { user: user.into(), team: team.name, setup_url, emailed })
    }
}

/// A new account and its personal team, which it owns.
async fn insert_account<C: sea_orm::ConnectionTrait>(tx: &C, email: &str, admin: bool) -> ApiResult<(user::Model, crate::entity::team::Model)> {
    if repo::by_email(tx, email).await?.is_some() {
        return Err(ApiError::Conflict(format!("{email} already has an account")));
    }
    let user = repo::insert(tx, email, admin).await?;
    let team = teams::repo::insert_unique(tx, &teams::personal_name(email)).await?;
    teams::repo::add_member(tx, team.id, user.id, Role::Owner, false).await?;
    Ok((user, team))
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
