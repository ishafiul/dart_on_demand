use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use chrono::{Duration, Utc};
use sea_orm::{DatabaseConnection, Set, TransactionTrait};
use sha2::{Digest, Sha256};

use super::throttle::{PER_ACCOUNT, PER_CLIENT, WINDOW};
use super::model::{Authorize, SessionDto, TokenRequest, TokenResponse};
use super::pages::urlencode;
use super::repo;
use super::session::{describe, Browser};
use crate::audit::{self, Event};
use crate::auth::scope::{Scope, Scopes};
use crate::auth::{password, token, AuthUser};
use crate::entity::{oauth_code, session, user};
use crate::error::{ApiError, ApiResult};
use crate::two_step::model::{RecoveryCodes, Required, TwoStepDto, TwoStepProof, TwoStepRule, TwoStepSecret};
use crate::two_step::TwoStep;
use crate::{sso, tokens, users};

const SESSION_FOR: Duration = Duration::hours(12);
/// How exactly a session keeps when it was last used.
const SEEN_EVERY: Duration = Duration::minutes(5);
const INVITE_FOR: Duration = Duration::days(7);
/// Someone asked for it just now, and is waiting for it.
const RESET_FOR: Duration = Duration::hours(1);
const CODE_FOR: Duration = Duration::minutes(5);

/// The only client: the CLI.
pub const CLIENT_ID: &str = "dod";

#[derive(Clone)]
pub struct LoginService {
    db: DatabaseConnection,
    throttle: std::sync::Arc<super::throttle::Throttle>,
    /// Where the service is reached, for links in invites.
    pub site: crate::site::Site,
    pub two_step: TwoStep,
}

/// What still works after a password change.
#[derive(Clone, Copy)]
pub struct Keep<'a> {
    /// The session it was made from (its cookie).
    pub session: Option<&'a str>,
    pub tokens: Tokens,
}

#[derive(Clone, Copy)]
pub enum Tokens {
    All,
    /// This one, or none for 0 (no token has that id).
    Only(i64),
}

pub(crate) fn random_hex(n: usize) -> String {
    let mut b = vec![0u8; n];
    getrandom::fill(&mut b).expect("the OS random number generator failed");
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// `http://127.0.0.1:<port>/callback` (or localhost, or [::1]): the CLI on
/// this machine, nothing else.
fn loopback_redirect(uri: &str) -> bool {
    ["http://127.0.0.1:", "http://localhost:", "http://[::1]:"].iter().any(|host| {
        uri.strip_prefix(host)
            .and_then(|rest| rest.split_once('/'))
            .is_some_and(|(port, path)| port.parse::<u16>().is_ok_and(|p| p > 0) && path == "callback")
    })
}

/// A name for the token: `bob-mbp` from the CLI's hostname.
fn device_name(d: &str) -> String {
    let d: String = d.chars().filter(|c| c.is_ascii_alphanumeric() || "-_. ".contains(*c)).take(64).collect();
    if d.trim().is_empty() {
        "unknown machine".into()
    } else {
        d.trim().to_string()
    }
}

fn too_many(secs: u64) -> ApiError {
    ApiError::TooMany(format!("too many failed sign-ins; try again in {} minutes", secs.div_ceil(60)), secs)
}

/// For someone signed in already, a wrong password or code is a mistake in
/// the form, not a sign that they're signed out.
fn own_password(e: ApiError) -> ApiError {
    match e {
        ApiError::Unauthorized => ApiError::BadRequest("your password isn't right".into()),
        e @ ApiError::TwoStep(_) => ApiError::BadRequest(e.to_string()),
        e => e,
    }
}

impl LoginService {
    pub fn new(db: DatabaseConnection, site: crate::site::Site, two_step: TwoStep) -> LoginService {
        LoginService { db, throttle: Default::default(), site, two_step }
    }

    /// Cookies get `Secure` when the service is reached over HTTPS.
    pub fn secure_cookies(&self) -> bool {
        self.site.secure()
    }

    /// The user, if the email and password match. One message for every
    /// failure, and the same time spent, so it doesn't reveal accounts.
    /// Throttled per account and per `client` (see `throttle`).
    pub async fn password_login(&self, email: &str, pw: &str, client: Option<std::net::IpAddr>) -> ApiResult<user::Model> {
        let u = self.check_password(email, pw, client).await?;
        self.throttle.succeeded(&u.email, client);
        Ok(u)
    }

    /// The user, if the password is right, and for an account with two-step
    /// sign-in also `code`. A wrong code counts like a wrong password.
    pub async fn sign_in(&self, email: &str, pw: &str, code: Option<&str>, client: Option<std::net::IpAddr>) -> ApiResult<user::Model> {
        let u = self.check_password(email, pw, client).await?;
        if let Some(t) = self.two_step.on(u.id).await? {
            let Some(code) = code.map(str::trim).filter(|c| !c.is_empty()) else {
                // Neither a failure, nor a success that clears earlier ones.
                self.throttle.unchecked(&u.email, client);
                return Err(ApiError::TwoStep(false));
            };
            if !self.two_step.check(&t, code).await? {
                self.failed(&u.email, true, client).await?;
                return Err(ApiError::TwoStep(true));
            }
        }
        self.throttle.succeeded(&u.email, client);
        Ok(u)
    }

    /// `code` alone, for someone who proved who they are another way: signed
    /// in with another service, or on an account without a password.
    pub async fn check_code(&self, u: &user::Model, code: &str, client: Option<std::net::IpAddr>) -> ApiResult<()> {
        self.throttle.start(&u.email, client).map_err(too_many)?;
        let ok = match self.two_step.on(u.id).await? {
            Some(t) => self.two_step.check(&t, code).await?,
            None => true,
        };
        if !ok {
            self.failed(&u.email, true, client).await?;
            return Err(ApiError::TwoStep(true));
        }
        self.throttle.succeeded(&u.email, client);
        Ok(())
    }

    /// The user, if the password is right. It counts as a failed sign-in
    /// until the caller tells `throttle` otherwise.
    async fn check_password(&self, email: &str, pw: &str, client: Option<std::net::IpAddr>) -> ApiResult<user::Model> {
        let email = email.trim().to_lowercase();
        if email.len() > super::throttle::MAX_EMAIL {
            return Err(ApiError::Unauthorized);
        }
        self.throttle.start(&email, client).map_err(too_many)?;
        let Some(_turn) = self.throttle.turn().await else {
            self.throttle.unchecked(&email, client);
            return Err(ApiError::TooMany("too many sign-ins at once; try again".into(), 5));
        };
        let u = users::repo::by_email(&self.db, &email).await?;
        let (stored, pw2) = (u.as_ref().and_then(|u| u.password_hash.clone()), pw.to_string());
        let ok = tokio::task::spawn_blocking(move || match stored {
            Some(h) => password::verify(&h, &pw2),
            None => {
                password::verify_nothing(&pw2);
                false
            }
        })
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;
        drop(_turn);
        match u {
            Some(u) if ok => Ok(u),
            u => {
                self.failed(&email, u.is_some(), client).await?;
                tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                Err(ApiError::Unauthorized)
            }
        }
    }

    /// Notes in the audit log when this failure locks the account (`known`:
    /// there is one) or the client out, not each failure: anyone can cause
    /// those, and as many as they like.
    async fn failed(&self, email: &str, known: bool, client: Option<std::net::IpAddr>) -> ApiResult<()> {
        let (account, address) = self.throttle.reached(email, client);
        let minutes = WINDOW.as_secs() / 60;
        let from = client.map(|ip| ip.to_canonical().to_string()).unwrap_or_else(|| "an unknown address".into());
        let mut told = Vec::new();
        if account && known {
            told.push(("signin.locked", format!("{email}, after {PER_ACCOUNT} failed sign-ins in {minutes} minutes, the last from {from}")));
        }
        if address {
            told.push(("signin.blocked", format!("{from}, after {PER_CLIENT} failed sign-ins in {minutes} minutes")));
        }
        for (action, detail) in told {
            audit::record(&self.db, Event { user_id: None, team_id: None, app: None, action, detail }).await?;
        }
        Ok(())
    }

    /// A new browser session: (cookie value, CSRF token).
    pub async fn new_session(&self, user_id: i64, browser: &Browser) -> ApiResult<(String, String)> {
        let raw = random_hex(32);
        let csrf = random_hex(16);
        repo::insert_session(&self.db, user_id, &token::hash(&raw), &csrf, Utc::now() + SESSION_FOR, browser).await?;
        let device = browser.agent.as_deref().and_then(super::session::describe).unwrap_or_else(|| "an unknown browser".into());
        let from = browser.ip.map(|ip| format!(" from {}", ip.to_canonical())).unwrap_or_default();
        let e = Event { user_id: Some(user_id), team_id: None, app: None, action: "signin", detail: format!("{device}{from}") };
        audit::record(&self.db, e).await?;
        Ok((raw, csrf))
    }

    pub async fn session(&self, raw: &str) -> ApiResult<Option<(session::Model, user::Model)>> {
        let Some(s) = repo::session(&self.db, &token::hash(raw)).await? else { return Ok(None) };
        if s.expires_at <= Utc::now() {
            repo::delete_session(&self.db, &s.hash).await?;
            return Ok(None);
        }
        let now = Utc::now();
        if now - s.seen_at.unwrap_or(s.created_at) >= SEEN_EVERY {
            repo::seen(&self.db, s.id, now).await?;
        }
        Ok(users::repo::by_id(&self.db, s.user_id).await?.map(|u| (s, u)))
    }

    pub async fn end_session(&self, raw: &str) -> ApiResult<()> {
        Ok(repo::delete_session(&self.db, &token::hash(raw)).await?)
    }

    pub async fn two_step(&self, me: &AuthUser) -> ApiResult<TwoStepDto> {
        me.require_own()?;
        let on = self.two_step.on(me.id()).await?;
        Ok(TwoStepDto {
            password: me.user.password_hash.is_some(),
            on: on.is_some(),
            on_since: on.and_then(|t| t.on_at),
            recovery_codes: self.two_step.recovery_left(me.id()).await?,
            required: self.two_step.required(&me.user).await?,
        })
    }

    /// Your password again: whoever finds your browser open can't lock you
    /// out with an app of theirs.
    pub async fn start_two_step(&self, me: &AuthUser, pw: &str, client: Option<std::net::IpAddr>) -> ApiResult<TwoStepSecret> {
        me.require_own()?;
        // Who signs in with another service may have no password.
        if me.user.password_hash.is_some() {
            self.password_login(&me.user.email, pw, client).await.map_err(own_password)?;
        }
        let url = self.site.public_url();
        let host = url.split_once("://").map_or(url.as_str(), |(_, h)| h);
        self.two_step.start(&me.user, host).await
    }

    /// Turns it on, and ends your sessions but `current`: they were made
    /// without a code.
    pub async fn confirm_two_step(&self, me: &AuthUser, code: &str, current: Option<i64>) -> ApiResult<RecoveryCodes> {
        me.require_own()?;
        let codes = self.two_step.confirm(&me.user, code).await?;
        repo::delete_other_sessions(&self.db, me.id(), current).await?;
        Ok(codes)
    }

    /// That it's you, with two-step sign-in on: both steps again.
    async fn prove(&self, me: &AuthUser, p: &TwoStepProof, client: Option<std::net::IpAddr>) -> ApiResult<user::Model> {
        me.require_own()?;
        if self.two_step.on(me.id()).await?.is_none() {
            return Err(ApiError::Conflict("two-step sign-in is off".into()));
        }
        if me.user.password_hash.is_none() {
            self.check_code(&me.user, &p.code, client).await.map_err(own_password)?;
            return Ok(me.user.clone());
        }
        self.sign_in(&me.user.email, &p.password, Some(&p.code), client).await.map_err(own_password)
    }

    pub async fn turn_off_two_step(&self, me: &AuthUser, p: TwoStepProof, client: Option<std::net::IpAddr>) -> ApiResult<()> {
        me.require_own()?;
        if self.two_step.required(&me.user).await? {
            return Err(ApiError::Conflict("this server requires two-step sign-in for your account".into()));
        }
        let u = self.prove(me, &p, client).await?;
        self.two_step.turn_off(&u, Some(u.id)).await
    }

    pub async fn new_recovery_codes(&self, me: &AuthUser, p: TwoStepProof, client: Option<std::net::IpAddr>) -> ApiResult<RecoveryCodes> {
        let u = self.prove(me, &p, client).await?;
        self.two_step.new_recovery(u.id).await
    }

    pub async fn two_step_rule(&self, me: &AuthUser) -> ApiResult<TwoStepRule> {
        me.require_admin()?;
        Ok(TwoStepRule { required: self.two_step.rule().await? })
    }

    /// Who has to use it (admins). Whoever requires it has it on, so they
    /// know it works here, and don't lock themselves out.
    pub async fn set_two_step_rule(&self, me: &AuthUser, required: Required) -> ApiResult<()> {
        me.require_admin()?;
        me.require_own()?;
        if required != Required::Nobody && self.two_step.on(me.id()).await?.is_none() {
            return Err(ApiError::Conflict("set up two-step sign-in for yourself first, on your Account page".into()));
        }
        self.two_step.set_rule(me.id(), required).await
    }

    /// Your browsers signed in to the console, newest first. `current`: the
    /// session asking.
    pub async fn sessions(&self, me: &AuthUser, current: Option<i64>) -> ApiResult<Vec<SessionDto>> {
        me.require_own()?;
        let all = repo::sessions(&self.db, me.id()).await?;
        Ok(all
            .into_iter()
            .map(|s| SessionDto {
                id: s.id,
                device: s.agent.as_deref().and_then(describe),
                ip: s.ip,
                created_at: s.created_at,
                seen_at: s.seen_at.unwrap_or(s.created_at),
                expires_at: s.expires_at,
                current: current == Some(s.id),
            })
            .collect())
    }

    /// Ends one of your sessions.
    pub async fn end_own_session(&self, me: &AuthUser, id: i64) -> ApiResult<()> {
        me.require_own()?;
        if repo::delete_session_of(&self.db, me.id(), id).await? {
            Ok(())
        } else {
            Err(ApiError::NotFound("no such session: it may have ended already".into()))
        }
    }

    /// Ends all your sessions but `current`.
    pub async fn end_other_sessions(&self, me: &AuthUser, current: Option<i64>) -> ApiResult<()> {
        me.require_own()?;
        repo::delete_other_sessions(&self.db, me.id(), current).await?;
        Ok(())
    }

    /// A link to set a password, good for a week. `by`: the admin who gets
    /// to see it.
    pub async fn invite(&self, user_id: i64, by: Option<i64>) -> ApiResult<String> {
        self.password_link(user_id, by, INVITE_FOR).await
    }

    /// A link to set a new password, good for an hour, for the account's own
    /// inbox.
    pub async fn reset_link(&self, user_id: i64) -> ApiResult<String> {
        self.password_link(user_id, None, RESET_FOR).await
    }

    async fn password_link(&self, user_id: i64, by: Option<i64>, good_for: Duration) -> ApiResult<String> {
        let raw = random_hex(24);
        repo::insert_invite(&self.db, user_id, &token::hash(&raw), Utc::now() + good_for, by).await?;
        Ok(format!("{}/setup?code={raw}", self.site.public_url()))
    }

    /// The account an unused, unexpired invite is for.
    pub async fn invite_user(&self, raw: &str) -> ApiResult<user::Model> {
        let bad = || ApiError::NotFound("this link is invalid, used or expired: ask for a new one".into());
        let i = repo::invite(&self.db, &token::hash(raw)).await?.ok_or_else(bad)?;
        if i.used_at.is_some() || i.expires_at <= Utc::now() {
            return Err(bad());
        }
        users::repo::by_id(&self.db, i.user_id).await?.ok_or_else(bad)
    }

    /// Sets `u`'s password directly (first run, or a password change), and
    /// ends what the old one gave access to, except `keep`.
    pub async fn set_password(&self, u: user::Model, pw: &str, keep: Keep<'_>) -> ApiResult<()> {
        password::check(pw).map_err(ApiError::BadRequest)?;
        let pw = pw.to_string();
        let h = tokio::task::spawn_blocking(move || password::hash(&pw)).await.map_err(|e| ApiError::Internal(e.to_string()))?;
        let tx = self.db.begin().await?;
        let e = Event { user_id: Some(u.id), team_id: None, app: None, action: "user.password", detail: u.email.clone() };
        repo::end_access(&tx, u.id, keep.session.map(token::hash).as_deref()).await?;
        if let Tokens::Only(id) = keep.tokens {
            tokens::repo::delete_others(&tx, u.id, id).await?;
        }
        repo::set_password(&tx, u, h).await?;
        audit::record(&tx, e).await?;
        tx.commit().await?;
        Ok(())
    }

    /// How many API tokens an account has: a new password from a link
    /// revokes them.
    pub async fn token_count(&self, user_id: i64) -> ApiResult<u64> {
        Ok(tokens::repo::count(&self.db, user_id).await?)
    }

    /// Sets the password from an invite; the invite can't be used again.
    /// Whoever asks for a new link may have lost the account to someone, so
    /// every session, other link and API token of it stops working, and so
    /// do the services connected to it.
    pub async fn accept_invite(&self, raw: &str, pw: &str) -> ApiResult<user::Model> {
        password::check(pw).map_err(ApiError::BadRequest)?;
        let u = self.invite_user(raw).await?;
        let pw = pw.to_string();
        let h = tokio::task::spawn_blocking(move || password::hash(&pw)).await.map_err(|e| ApiError::Internal(e.to_string()))?;
        let tx = self.db.begin().await?;
        let i = repo::invite(&tx, &token::hash(raw)).await?.ok_or(ApiError::Unauthorized)?;
        if !repo::use_invite(&tx, i.id).await? {
            return Err(ApiError::NotFound("this link was used already: ask for a new one".into()));
        }
        repo::end_access(&tx, u.id, None).await?;
        sso::repo::delete_for(&tx, u.id).await?;
        tokens::repo::delete_others(&tx, u.id, 0).await?;
        repo::set_password(&tx, u.clone(), h).await?;
        let e = Event { user_id: Some(u.id), team_id: None, app: None, action: "user.password", detail: u.email.clone() };
        audit::record(&tx, e).await?;
        tx.commit().await?;
        Ok(u)
    }

    /// Checks a `/oauth/authorize` request; returns the scopes `u` can grant
    /// of what it asks for. Without a `scope` that is all of them, but only
    /// as the page opens (`first`): the form it sends back says what the page
    /// showed, so there nothing means nothing. Errors are shown on the page,
    /// never sent to `redirect_uri`.
    pub fn check(&self, r: &Authorize, u: Option<&user::Model>, first: bool) -> Result<Scopes, String> {
        if r.client_id != CLIENT_ID {
            return Err(format!("unknown client {:?}", r.client_id));
        }
        if r.response_type != "code" {
            return Err("response_type must be code".into());
        }
        if !loopback_redirect(&r.redirect_uri) {
            return Err("redirect_uri must be http://127.0.0.1:<port>/callback".into());
        }
        if r.code_challenge_method != "S256" || r.code_challenge.len() != 43 {
            return Err("a PKCE S256 code_challenge is required".into());
        }
        if r.state.is_empty() || r.state.len() > 256 {
            return Err("state is required".into());
        }
        let all = first && r.scope.trim().is_empty();
        let mut s = if all { Scopes::all() } else { Scopes::parse(&r.scope)? };
        if let Some(u) = u {
            s = LoginService::grantable(u, s);
        }
        if s.iter().next().is_none() {
            return Err("it asks for no permission your account can give".into());
        }
        Ok(s)
    }

    /// What `u` can actually grant of `asked`: admin only for admins.
    pub fn grantable(u: &user::Model, asked: Scopes) -> Scopes {
        if u.admin {
            asked
        } else {
            asked.without(Scope::Admin)
        }
    }

    /// After "Allow": a one-time code, and where to send the browser.
    pub async fn approve(&self, u: &user::Model, r: &Authorize, scopes: &Scopes) -> ApiResult<String> {
        let raw = random_hex(32);
        let code = oauth_code::ActiveModel {
            user_id: Set(u.id),
            hash: Set(token::hash(&raw)),
            challenge: Set(r.code_challenge.clone()),
            redirect_uri: Set(r.redirect_uri.clone()),
            scopes: Set(scopes.to_text()),
            device: Set(device_name(&r.device)),
            created_at: Set(Utc::now()),
            expires_at: Set(Utc::now() + CODE_FOR),
            used_at: Set(None),
            ..Default::default()
        };
        repo::insert_code(&self.db, code).await?;
        Ok(format!("{}?code={raw}&state={}", r.redirect_uri, urlencode(&r.state)))
    }

    pub fn deny(r: &Authorize) -> String {
        format!("{}?error=access_denied&state={}", r.redirect_uri, urlencode(&r.state))
    }

    /// A code and its PKCE verifier for an API token.
    pub async fn exchange(&self, req: TokenRequest) -> ApiResult<TokenResponse> {
        let bad = |why: &str| ApiError::BadRequest(format!("invalid_grant: {why}"));
        if req.grant_type != "authorization_code" || req.client_id != CLIENT_ID {
            return Err(ApiError::BadRequest("unsupported_grant_type: want authorization_code for client dod".into()));
        }
        let c = repo::code(&self.db, &token::hash(&req.code)).await?.ok_or_else(|| bad("unknown code"))?;
        if c.used_at.is_some() {
            return Err(bad("code already used"));
        }
        if c.expires_at <= Utc::now() {
            return Err(bad("code expired: run dod login again"));
        }
        if c.redirect_uri != req.redirect_uri {
            return Err(bad("redirect_uri doesn't match"));
        }
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(req.code_verifier.as_bytes()));
        if challenge != c.challenge {
            return Err(bad("code_verifier doesn't match"));
        }
        let u = users::repo::by_id(&self.db, c.user_id).await?.ok_or_else(|| bad("the account is gone"))?;
        let tx = self.db.begin().await?;
        if !repo::use_code(&tx, c.id).await? {
            return Err(bad("code already used"));
        }
        let new = token::generate();
        let name = format!("dod on {}", c.device);
        tokens::repo::insert(&tx, u.id, &name, &new, None, &c.scopes, None, None).await?;
        let e = Event { user_id: Some(u.id), team_id: None, app: None, action: "login", detail: format!("{name} ({})", c.scopes) };
        audit::record(&tx, e).await?;
        tx.commit().await?;
        Ok(TokenResponse { access_token: new.raw, token_type: "bearer".into(), scope: c.scopes, email: u.email })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redirects_only_to_this_machine() {
        assert!(loopback_redirect("http://127.0.0.1:53682/callback"));
        assert!(loopback_redirect("http://localhost:1/callback"));
        assert!(loopback_redirect("http://[::1]:8080/callback"));
        for bad in [
            "https://evil.com/callback",
            "http://127.0.0.1.evil.com:80/callback",
            "http://127.0.0.1:80/other",
            "http://127.0.0.1:0/callback",
            "http://127.0.0.1:80/callback?x=1",
            "http://localhost@evil.com:80/callback",
        ] {
            assert!(!loopback_redirect(bad), "{bad}");
        }
    }
}
