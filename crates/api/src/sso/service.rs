use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::prelude::{Engine, BASE64_URL_SAFE_NO_PAD};
use sea_orm::DatabaseConnection;
use sha2::{Digest, Sha256};

use super::client::{Endpoints, Person};
use super::model::{Connected, ConnectionDto, SignInOption};
use super::{repo, Provider, SsoConfig};
use crate::audit::{self, Event};
use crate::auth::AuthUser;
use crate::entity::user;
use crate::error::{ApiError, ApiResult};
use crate::login::{random_hex, LoginService};
use crate::users;

/// How long signing in at the provider, or entering the code after it, may
/// take.
const FLOW_FOR: Duration = Duration::from_secs(600);
/// People signing in at once; past it the oldest has to start again.
const MAX_FLOWS: usize = 10_000;
/// How long a discovery document is used.
const DISCOVERED_FOR: Duration = Duration::from_secs(3600);

/// A browser between leaving and coming back. Its cookie holds the key.
#[derive(Clone)]
enum Flow {
    /// At the provider.
    Away { provider: &'static str, verifier: String, next: String, connect: Option<i64> },
    /// Back, on an account that takes a code too.
    Code { user_id: i64 },
}

/// Why someone who came back isn't signed in.
#[derive(Debug, PartialEq)]
pub enum Refused {
    /// They said no, or it took too long.
    Cancelled,
    /// The provider didn't answer as it should; it's in the log.
    Failed,
    NoAccount,
    /// Another account here has it already.
    Taken,
}

pub enum Back {
    SignedIn(user::Model, String),
    /// The cookie's new value, for the second step.
    Code(String, String),
    Connected,
}

#[derive(Clone)]
pub struct SsoService {
    db: DatabaseConnection,
    login: LoginService,
    providers: Arc<Vec<Provider>>,
    flows: Arc<Mutex<HashMap<String, (Flow, Instant)>>>,
    discovered: Arc<Mutex<HashMap<&'static str, (Endpoints, Instant)>>>,
}

impl SsoService {
    pub fn new(db: DatabaseConnection, login: LoginService, cfg: SsoConfig) -> SsoService {
        SsoService { db, login, providers: Arc::new(cfg.providers), flows: Default::default(), discovered: Default::default() }
    }

    pub fn options(&self) -> Vec<SignInOption> {
        self.providers.iter().map(|p| SignInOption { id: p.id.into(), name: p.name.clone() }).collect()
    }

    /// The provider's name for an identity's issuer, while it's set up.
    pub fn name_of(&self, issuer: &str) -> Option<String> {
        self.providers.iter().find(|p| p.issuer() == issuer).map(|p| p.name.clone())
    }

    fn provider(&self, id: &str) -> ApiResult<Provider> {
        let p = self.providers.iter().find(|p| p.id == id);
        p.cloned().ok_or_else(|| ApiError::NotFound(format!("signing in with {id:?} isn't set up on this server")))
    }

    fn redirect_uri(&self, p: &Provider) -> String {
        format!("{}/oauth/callback/{}", self.login.site.public_url().trim_end_matches('/'), p.id)
    }

    async fn endpoints(&self, p: &Provider) -> Result<Endpoints, String> {
        if let Some((e, at)) = self.discovered.lock().unwrap().get(p.id) {
            if at.elapsed() < DISCOVERED_FOR {
                return Ok(e.clone());
            }
        }
        let one = p.clone();
        let e = tokio::task::spawn_blocking(move || one.endpoints()).await.map_err(|e| e.to_string())??;
        self.discovered.lock().unwrap().insert(p.id, (e.clone(), Instant::now()));
        Ok(e)
    }

    fn keep(&self, key: &str, flow: Flow) {
        let mut flows = self.flows.lock().unwrap();
        if flows.len() >= MAX_FLOWS {
            flows.retain(|_, (_, at)| at.elapsed() < FLOW_FOR);
            if flows.len() >= MAX_FLOWS {
                if let Some(oldest) = flows.iter().min_by_key(|(_, (_, at))| *at).map(|(k, _)| k.clone()) {
                    flows.remove(&oldest);
                }
            }
        }
        flows.insert(key.to_string(), (flow, Instant::now()));
    }

    fn take(&self, key: &str) -> Option<Flow> {
        self.flows.lock().unwrap().remove(key).filter(|(_, at)| at.elapsed() < FLOW_FOR).map(|(f, _)| f)
    }

    /// Starts signing in, or for `connect` adding the service to that
    /// account: where to send the browser, and its cookie.
    pub async fn start(&self, id: &str, next: &str, connect: Option<&AuthUser>) -> ApiResult<(String, String)> {
        if let Some(me) = connect {
            me.require_own()?;
        }
        let p = self.provider(id)?;
        let at = self.endpoints(&p).await.map_err(|e| {
            tracing::error!("signing in with {}: {e}", p.name);
            ApiError::Unavailable(format!("{} can't be reached right now: try again later", p.name))
        })?;
        let (state, verifier) = (random_hex(32), random_hex(32));
        let challenge = BASE64_URL_SAFE_NO_PAD.encode(Sha256::digest(&verifier));
        let url = p.authorize_url(&at, &self.redirect_uri(&p), &state, &challenge);
        self.keep(&state, Flow::Away { provider: p.id, verifier, next: next.into(), connect: connect.map(AuthUser::id) });
        Ok((url, state))
    }

    /// Whether `state` was given out to connect a service, not to sign in.
    pub fn connecting(&self, state: &str) -> bool {
        matches!(self.flows.lock().unwrap().get(state), Some((Flow::Away { connect: Some(_), .. }, _)))
    }

    /// The browser is back with a `code`. `state` must be the one its cookie
    /// has, or someone else's sign-in was slipped to it. `current`: who is
    /// signed in in it.
    pub async fn back(&self, id: &str, state: &str, cookie: Option<&str>, code: Option<&str>, current: Option<i64>) -> Result<Back, Refused> {
        if state.is_empty() || cookie != Some(state) {
            return Err(Refused::Cancelled);
        }
        let Some(Flow::Away { provider, verifier, next, connect }) = self.take(state) else { return Err(Refused::Cancelled) };
        let (Some(code), true) = (code, provider == id) else { return Err(Refused::Cancelled) };
        let failed = |e: String| {
            tracing::error!("signing in with {id}: {e}");
            Refused::Failed
        };
        let p = self.provider(id).map_err(|e| failed(e.to_string()))?;
        let at = self.endpoints(&p).await.map_err(failed)?;
        let (one, code, redirect) = (p.clone(), code.to_string(), self.redirect_uri(&p));
        let person = tokio::task::spawn_blocking(move || one.person(&at, &code, &verifier, &redirect)).await;
        let person = person.map_err(|e| failed(e.to_string()))?.map_err(failed)?;
        let db = |e: ApiError| failed(e.to_string());
        if let Some(user_id) = connect {
            // Still the one who asked for it.
            if current != Some(user_id) {
                return Err(Refused::Cancelled);
            }
            return match self.connect(&p, user_id, &person).await.map_err(db)? {
                true => Ok(Back::Connected),
                false => Err(Refused::Taken),
            };
        }
        let u = self.account(&p, &person).await.map_err(db)?.ok_or(Refused::NoAccount)?;
        if self.login.two_step.on(u.id).await.map_err(db)?.is_some() {
            let key = random_hex(32);
            self.keep(&key, Flow::Code { user_id: u.id });
            return Ok(Back::Code(key, next));
        }
        Ok(Back::SignedIn(u, next))
    }

    /// The account `person` signs in to: the one they're connected to, else
    /// the one with their address, which they're then connected to.
    async fn account(&self, p: &Provider, person: &Person) -> ApiResult<Option<user::Model>> {
        if let Some(i) = repo::find(&self.db, p.issuer(), &person.subject).await? {
            return Ok(users::repo::by_id(&self.db, i.user_id).await?);
        }
        for email in &person.emails {
            let Some(u) = users::repo::by_email(&self.db, email).await? else { continue };
            // An account has one identity per provider. Another with its
            // address would be someone else, or need the Account page.
            if repo::of_user(&self.db, u.id).await?.iter().any(|i| i.issuer == p.issuer()) {
                continue;
            }
            self.add(p, u.id, person).await?;
            return Ok(Some(u));
        }
        Ok(None)
    }

    /// False if another account has it.
    async fn connect(&self, p: &Provider, user_id: i64, person: &Person) -> ApiResult<bool> {
        if let Some(i) = repo::find(&self.db, p.issuer(), &person.subject).await? {
            return Ok(i.user_id == user_id);
        }
        for old in repo::of_user(&self.db, user_id).await?.into_iter().filter(|i| i.issuer == p.issuer()) {
            repo::delete(&self.db, old.id).await?;
        }
        self.add(p, user_id, person).await?;
        Ok(true)
    }

    async fn add(&self, p: &Provider, user_id: i64, person: &Person) -> ApiResult<()> {
        repo::insert(&self.db, user_id, p.issuer(), &person.subject, &person.label).await?;
        let detail = format!("{}: {}", p.name, person.label);
        let e = Event { user_id: Some(user_id), team_id: None, app: None, action: "user.connect", detail };
        Ok(audit::record(&self.db, e).await?)
    }

    /// The second step: the account whose browser has `cookie`, if `code` is
    /// right. A wrong one can be tried again, and counts as a failed sign-in.
    pub async fn second_step(&self, cookie: Option<&str>, code: &str, client: Option<IpAddr>) -> ApiResult<user::Model> {
        let flow = cookie.and_then(|c| self.flows.lock().unwrap().get(c).cloned());
        let Some((Flow::Code { user_id }, at)) = flow else { return Err(ApiError::Unauthorized) };
        if at.elapsed() >= FLOW_FOR {
            return Err(ApiError::Unauthorized);
        }
        let u = users::repo::by_id(&self.db, user_id).await?.ok_or(ApiError::Unauthorized)?;
        self.login.check_code(&u, code, client).await?;
        self.take(cookie.unwrap_or_default()).ok_or(ApiError::Unauthorized)?;
        Ok(u)
    }

    pub async fn connections(&self, me: &AuthUser) -> ApiResult<Vec<ConnectionDto>> {
        me.require_own()?;
        let mine = repo::of_user(&self.db, me.id()).await?;
        let one = |p: &Provider| {
            let i = mine.iter().find(|i| i.issuer == p.issuer());
            let connected = i.map(|i| Connected { label: i.label.clone(), since: i.created_at });
            ConnectionDto { id: p.id.into(), name: p.name.clone(), connected }
        };
        Ok(self.providers.iter().map(one).collect())
    }

    /// Refused when it's the only way in to the account.
    pub async fn disconnect(&self, me: &AuthUser, id: &str) -> ApiResult<()> {
        me.require_own()?;
        let p = self.provider(id)?;
        let mine = repo::of_user(&self.db, me.id()).await?;
        let Some(i) = mine.iter().find(|i| i.issuer == p.issuer()) else {
            return Err(ApiError::NotFound(format!("{} isn't connected", p.name)));
        };
        let other = mine.iter().any(|o| o.id != i.id && self.name_of(&o.issuer).is_some());
        if me.user.password_hash.is_none() && !other {
            return Err(ApiError::Conflict(format!("{} is your only way to sign in: set a password first, with \"Forgot your password?\" on the sign-in page", p.name)));
        }
        repo::delete(&self.db, i.id).await?;
        let detail = format!("{}: {}", p.name, i.label);
        let e = Event { user_id: Some(me.id()), team_id: None, app: None, action: "user.disconnect", detail };
        Ok(audit::record(&self.db, e).await?)
    }
}
