use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::prelude::{Engine, BASE64_STANDARD, BASE64_URL_SAFE_NO_PAD};
use chrono::Utc;
use sea_orm::{DatabaseConnection, TransactionTrait};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::client::{Answer, Hub};
use super::jwt::{self, Key, Run};
use super::model::{
    AppGithub, ChangeRepo, ConnectRepo, ConnectedRepo, GithubAppDto, GithubManifest, GithubRepoDto, GithubStatus, ImportRepo, ImportedApp,
    RunIdentity, RunToken, WorkflowPullRequest,
};
use super::repo;
use super::workflow::{self, Kind, Workflow};
use crate::apps::AppService;
use crate::audit::{self, Event};
use crate::auth::{token, AuthUser, Only};
use crate::entity::{app, github_repo, team, user};
use crate::error::{ApiError, ApiResult};
use crate::live::LiveService;
use crate::login::pages::urlencode;
use crate::login::random_hex;
use crate::secrets::crypto::MasterKey;
use crate::site::Site;
use crate::{apps, settings, teams, tokens, users};

/// The setting with the GitHub App, sealed.
const APP: &str = "github_app";
/// How long someone may take on GitHub's pages.
const AWAY_FOR: Duration = Duration::from_secs(3600);
/// People on GitHub's pages at once; past it the oldest has to start again.
const MAX_AWAY: usize = 1000;
/// How long a sign-in with GitHub lasts here at most.
const SIGNED_IN_FOR: u64 = 8 * 3600;
/// How long a run's token works.
const RUN_FOR: chrono::Duration = chrono::Duration::hours(1);
/// What a run's token may do.
const RUN_SCOPES: &str = "apps:read apps:deploy";
/// GitHub's keys are asked for again after this long, and for a key that
/// isn't among them at most this often.
const KEYS_FOR: Duration = Duration::from_secs(3600);
const KEYS_AGAIN: Duration = Duration::from_secs(60);
/// Pages of 100 repositories looked at, for each account.
const MAX_PAGES: u32 = 10;

/// The GitHub App's keys, as they're kept.
#[derive(Clone, Serialize, Deserialize)]
struct Stored {
    id: u64,
    slug: String,
    name: String,
    client_id: String,
    client_secret: String,
    pem: String,
}

/// A browser at GitHub. Its cookie holds the key.
enum Away {
    /// To make the GitHub App.
    Making,
    /// To sign in with GitHub.
    SigningIn { verifier: String },
}

struct Flow {
    by: i64,
    next: String,
    away: Away,
    since: Instant,
}

/// Someone signed in with GitHub. Never stored: signing in again is a click.
#[derive(Clone)]
struct Person {
    login: String,
    token: String,
    until: Instant,
}

#[derive(Clone)]
pub struct GithubService {
    db: DatabaseConnection,
    apps: AppService,
    live: LiveService,
    site: Site,
    master: MasterKey,
    hub: Arc<Hub>,
    flows: Arc<Mutex<HashMap<String, Flow>>>,
    people: Arc<Mutex<HashMap<i64, Person>>>,
    keys: Arc<tokio::sync::Mutex<Keys>>,
}

/// Coming back from GitHub didn't work. Why is in the log: the address could
/// be anyone's.
pub struct Failed;

fn failed(doing: &str, e: &ApiError) -> Failed {
    tracing::error!("{doing}: {e}");
    Failed
}

/// Bytes of a build command.
const MOST_BUILD: usize = 2000;

/// GitHub's keys, and when they were read.
type Keys = Option<(Vec<Key>, Instant)>;

/// A repository someone may connect.
struct Found {
    id: i64,
    repo: String,
    branch: String,
}

/// What the workflow does with it, checked.
struct Steps<'a> {
    path: &'a str,
    build: &'a str,
    previews: bool,
}

/// `owner/name`, as it can go in an address.
fn check_repo(repo: &str) -> ApiResult<&str> {
    let part = |p: &str| !p.is_empty() && p.len() <= 100 && p != "." && p != ".." && p.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b));
    match repo.trim().split_once('/') {
        Some((owner, name)) if part(owner) && part(name) => Ok(repo.trim()),
        _ => Err(ApiError::BadRequest(format!("{repo:?} isn't a repository like owner/name"))),
    }
}

/// Branches and folders go into the workflow and into addresses as they are.
fn plain(s: &str) -> bool {
    s.len() <= 200
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_./".contains(&b))
        && s.split('/').all(|p| !p.is_empty() && p != "." && p != "..")
}

fn check_branch(branch: &str) -> ApiResult<String> {
    let branch = branch.trim();
    if plain(branch) && !branch.starts_with('-') {
        return Ok(branch.to_string());
    }
    Err(ApiError::BadRequest(format!("branch {branch:?}: use a branch with only letters, digits, -, _, . and / in its name")))
}

fn check_path(path: &str) -> ApiResult<String> {
    let path = path.trim().trim_start_matches("./").trim_end_matches('/');
    if path.is_empty() || path == "." || plain(path) {
        return Ok(if path == "." { String::new() } else { path.to_string() });
    }
    Err(ApiError::BadRequest(format!("folder {path:?}: give it from the repository's top, like apps/server, with only letters, digits, -, _ and .")))
}

/// Commands go into the workflow as a block of text, so any will do that YAML
/// takes as they are.
fn check_build(build: &str) -> ApiResult<String> {
    let build = build.replace("\r\n", "\n");
    let build = build.trim().lines().map(str::trim_end).collect::<Vec<_>>().join("\n");
    if build.len() > MOST_BUILD {
        return Err(ApiError::BadRequest(format!("the build command is longer than {MOST_BUILD} bytes: put it in a script in the repository")));
    }
    let odd = |c: char| (c.is_control() && c != '\n' && c != '\t') || matches!(c, '\u{2028}' | '\u{2029}' | '\u{feff}' | '\u{fffe}' | '\u{ffff}');
    if build.contains(odd) {
        return Err(ApiError::BadRequest("the build command has characters that can't be seen: type it again".into()));
    }
    Ok(build)
}

/// What a run may do: true for previews only. Err: why nothing.
fn allowed(c: &github_repo::Model, run: &Run) -> Result<bool, String> {
    // Others, like pull_request_target, run on the main branch for what
    // someone else sent.
    let known = ["push", "workflow_dispatch", "schedule", "pull_request"];
    if !known.contains(&run.event_name.as_str()) {
        return Err(format!("a run for {} can't deploy: use push, pull_request, workflow_dispatch or schedule", run.event_name));
    }
    if run.event_name != "pull_request" && run.git_ref == format!("refs/heads/{}", c.branch) {
        return Ok(false);
    }
    if c.previews {
        return Ok(true);
    }
    Err(format!("the app is deployed from the branch {} only, and previews are off: change that in its settings in the console", c.branch))
}

fn not_made() -> ApiError {
    ApiError::Conflict("this server has no GitHub App yet: an admin makes one in an app's settings in the console".into())
}

impl GithubService {
    pub fn new(db: DatabaseConnection, apps: AppService, live: LiveService, site: Site, master: MasterKey, hub: Hub) -> GithubService {
        GithubService {
            db,
            apps,
            live,
            site,
            master,
            hub: Arc::new(hub),
            flows: Default::default(),
            people: Default::default(),
            keys: Default::default(),
        }
    }

    pub fn with_apps(mut self, apps: AppService) -> GithubService {
        self.apps = apps;
        self
    }

    /// Another GitHub, for tests.
    pub fn with_hub(mut self, hub: Hub) -> GithubService {
        self.hub = Arc::new(hub);
        self
    }

    // The GitHub App.

    async fn stored(&self) -> ApiResult<Option<Stored>> {
        let Some(text) = settings::get(&self.db, APP).await? else { return Ok(None) };
        let bad = |e: String| ApiError::Internal(format!("the GitHub App: {e}"));
        let sealed = BASE64_STANDARD.decode(text).map_err(|e| bad(e.to_string()))?;
        let bytes = self.master.open_github(&sealed).map_err(bad)?;
        serde_json::from_slice(&bytes).map(Some).map_err(|e| bad(e.to_string()))
    }

    async fn made(&self) -> ApiResult<Stored> {
        self.stored().await?.ok_or_else(not_made)
    }

    fn app_page(&self, a: &Stored) -> String {
        format!("{}/apps/{}", self.hub.site, a.slug)
    }

    pub async fn status(&self, me: &AuthUser) -> ApiResult<GithubStatus> {
        let app = self.stored().await?.map(|a| {
            let url = self.app_page(&a);
            GithubAppDto { install_url: format!("{url}/installations/new"), url, name: a.name }
        });
        let signed_in_as = app.as_ref().and(self.person(me.id())).map(|p| p.login);
        Ok(GithubStatus { app, signed_in_as, local_only: self.site.loopback() })
    }

    fn keep(&self, flow: Flow) -> String {
        let key = random_hex(32);
        let mut flows = self.flows.lock().unwrap();
        flows.retain(|_, f| f.since.elapsed() < AWAY_FOR);
        if flows.len() >= MAX_AWAY {
            if let Some(oldest) = flows.iter().min_by_key(|(_, f)| f.since).map(|(k, _)| k.clone()) {
                flows.remove(&oldest);
            }
        }
        flows.insert(key.clone(), flow);
        key
    }

    /// The flow `state` is for, once: only for the browser and the person it
    /// was started by.
    fn take(&self, state: &str, cookie: Option<&str>, current: Option<&user::Model>) -> Option<Flow> {
        if state.is_empty() || cookie != Some(state) {
            return None;
        }
        let mut flows = self.flows.lock().unwrap();
        let theirs = flows.get(state).is_some_and(|f| f.since.elapsed() < AWAY_FOR && current.is_some_and(|u| u.id == f.by));
        flows.remove(state).filter(|_| theirs)
    }

    /// What to send GitHub to make this server's App, and the browser's
    /// cookie.
    pub async fn make(&self, me: &AuthUser, organization: Option<&str>, next: &str) -> ApiResult<(GithubManifest, String)> {
        me.require_admin()?;
        if self.stored().await?.is_some() {
            return Err(ApiError::Conflict("this server has a GitHub App already: remove that one first".into()));
        }
        let owner = match organization.map(str::trim).filter(|o| !o.is_empty()) {
            None => String::new(),
            Some(o) if o.len() <= 39 && o.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') => format!("/organizations/{o}"),
            Some(o) => return Err(ApiError::BadRequest(format!("{o:?} isn't the name of a GitHub organization, as in github.com/<name>"))),
        };
        let here = self.site.public_url();
        let host = here.split("://").last().unwrap_or_default().replace(':', "-");
        let manifest = json!({
            // Unique on GitHub, at most 34 characters; it can be changed on
            // the page there.
            "name": format!("dod {host}").chars().take(34).collect::<String>().trim_end_matches(['.', '-']),
            "url": here,
            "description": "Deploys apps from GitHub to Dart on Demand.",
            "redirect_url": format!("{here}/oauth/github-app/made"),
            "callback_urls": [format!("{here}/oauth/github-app/back")],
            "setup_url": format!("{here}/oauth/github-app/installed"),
            "setup_on_update": true,
            // So people can install it on their own accounts, and not only
            // on its owner's. Who connects an app still needs an account here.
            "public": true,
            // To open the pull request with the workflow.
            "default_permissions": { "metadata": "read", "contents": "write", "pull_requests": "write", "workflows": "write" },
            "default_events": [],
        });
        let state = self.keep(Flow { by: me.id(), next: next.into(), away: Away::Making, since: Instant::now() });
        let url = format!("{}{owner}/settings/apps/new?state={state}", self.hub.site);
        Ok((GithubManifest { url, manifest: manifest.to_string() }, state))
    }

    /// GitHub made the App: gets its keys and keeps them. Returns the page to
    /// go on to; Err: it didn't work.
    pub async fn made_it(&self, state: &str, cookie: Option<&str>, code: Option<&str>, current: Option<&user::Model>) -> Result<String, Failed> {
        let flow = self.take(state, cookie, current).ok_or(Failed)?;
        // Still an admin.
        let (Away::Making, Some(code), true) = (&flow.away, code, current.is_some_and(|u| u.admin)) else { return Err(Failed) };
        self.keep_app(flow.by, code).await.map_err(|e| failed("making the GitHub App", &e))?;
        Ok(flow.next)
    }

    async fn keep_app(&self, by: i64, code: &str) -> ApiResult<()> {
        let path = format!("/app-manifests/{}/conversions", urlencode(code));
        let made = self.hub.api("POST", &path, None, None).await?;
        // Not the body: it has the keys.
        let app: Stored = match made.ok() {
            true => serde_json::from_value(made.body).map_err(|e| ApiError::Internal(format!("GitHub's answer: {e}")))?,
            false => return made.or_refused("give the App's keys").map(|_| ()),
        };
        let sealed = self.master.seal_github(&serde_json::to_vec(&app).expect("plain JSON"));
        let tx = self.db.begin().await?;
        settings::set(&tx, APP, Some(&BASE64_STANDARD.encode(sealed))).await?;
        audit::record(&tx, Event { user_id: Some(by), team_id: None, app: None, action: "github-app.create", detail: app.name }).await?;
        Ok(tx.commit().await?)
    }

    /// Forgets the App. Apps stay connected, and can be deployed again once
    /// there's another one with access to their repositories.
    pub async fn forget(&self, me: &AuthUser) -> ApiResult<()> {
        me.require_admin()?;
        let app = self.made().await?;
        let tx = self.db.begin().await?;
        settings::set(&tx, APP, None).await?;
        audit::record(&tx, Event { user_id: Some(me.id()), team_id: None, app: None, action: "github-app.delete", detail: app.name }).await?;
        tx.commit().await?;
        // Their tokens are the old App's.
        self.people.lock().unwrap().clear();
        Ok(())
    }

    /// Asks GitHub something as the App itself.
    async fn as_app(&self, method: &'static str, path: &str, body: Option<Value>) -> ApiResult<Answer> {
        let app = self.made().await?;
        let jwt = jwt::for_app(app.id, &app.pem, Utc::now().timestamp()).map_err(ApiError::Internal)?;
        let a = self.hub.api(method, path, Some(&jwt), body).await?;
        if a.status == 401 {
            return Err(ApiError::Conflict("GitHub doesn't know this server's GitHub App any more: an admin removes it here and makes a new one".into()));
        }
        Ok(a)
    }

    /// The App's installation that reaches the repository.
    async fn installation(&self, repo: &str) -> ApiResult<u64> {
        let a = self.as_app("GET", &format!("/repos/{repo}/installation"), None).await?;
        if matches!(a.status, 301 | 404) {
            return Err(ApiError::Conflict(format!("the GitHub App can't reach {repo}: give it that repository on GitHub first")));
        }
        let body = a.or_refused("say who installed the App")?;
        if !body["suspended_at"].is_null() {
            return Err(ApiError::Conflict(format!("the GitHub App is suspended for {repo}: unsuspend it on GitHub first")));
        }
        body["id"].as_u64().ok_or_else(|| ApiError::Internal("an installation without an id".into()))
    }

    // People.

    fn person(&self, user_id: i64) -> Option<Person> {
        let mut people = self.people.lock().unwrap();
        people.retain(|_, p| p.until > Instant::now());
        people.get(&user_id).cloned()
    }

    /// Where to send the browser to sign in with GitHub, and its cookie.
    pub async fn sign_in(&self, me: &AuthUser, next: &str) -> ApiResult<(String, String)> {
        me.require_own()?;
        let app = self.made().await?;
        let verifier = random_hex(32);
        let challenge = BASE64_URL_SAFE_NO_PAD.encode(Sha256::digest(&verifier));
        let state = self.keep(Flow { by: me.id(), next: next.into(), away: Away::SigningIn { verifier }, since: Instant::now() });
        let url = format!(
            "{}/login/oauth/authorize?client_id={}&redirect_uri={}&state={state}&code_challenge={challenge}&code_challenge_method=S256",
            self.hub.site,
            urlencode(&app.client_id),
            urlencode(&format!("{}/oauth/github-app/back", self.site.public_url())),
        );
        Ok((url, state))
    }

    /// They're back. Returns the page to go on to; Err: it didn't work.
    pub async fn signed_in(&self, state: &str, cookie: Option<&str>, code: Option<&str>, current: Option<&user::Model>) -> Result<String, Failed> {
        let flow = self.take(state, cookie, current).ok_or(Failed)?;
        let (Away::SigningIn { verifier }, Some(code)) = (&flow.away, code) else { return Err(Failed) };
        let p = self.who(code, verifier).await.map_err(|e| failed("signing in with GitHub", &e))?;
        self.people.lock().unwrap().insert(flow.by, p);
        Ok(flow.next)
    }

    async fn who(&self, code: &str, verifier: &str) -> ApiResult<Person> {
        let app = self.made().await?;
        let form = json!({
            "client_id": app.client_id, "client_secret": app.client_secret, "code": code, "code_verifier": verifier,
            "redirect_uri": format!("{}/oauth/github-app/back", self.site.public_url()),
        });
        let a = self.hub.user_token(form).await?;
        let token = a.text("access_token");
        if token.is_empty() {
            return Err(ApiError::Conflict(format!("no token: {} {}", a.status, a.text("error"))));
        }
        let secs = a.body["expires_in"].as_u64().unwrap_or(SIGNED_IN_FOR).min(SIGNED_IN_FOR);
        let until = Instant::now() + Duration::from_secs(secs);
        let me = self.hub.api("GET", "/user", Some(&token), None).await?.or_refused("say who you are")?;
        Ok(Person { login: me["login"].as_str().unwrap_or_default().into(), token, until })
    }

    /// Asks GitHub something as the person.
    async fn as_person(&self, me: &AuthUser, path: &str) -> ApiResult<Answer> {
        let again = || ApiError::Conflict("sign in with GitHub first".into());
        let p = self.person(me.id()).ok_or_else(again)?;
        let a = self.hub.api("GET", path, Some(&p.token), None).await?;
        if a.status == 401 {
            self.people.lock().unwrap().remove(&me.id());
            return Err(again());
        }
        Ok(a)
    }

    /// The repositories `me` can push to, that the App can reach.
    pub async fn repos(&self, me: &AuthUser) -> ApiResult<Vec<GithubRepoDto>> {
        me.require_own()?;
        self.made().await?;
        let list = |v: &Value, key: &str| v[key].as_array().cloned().unwrap_or_default();
        let accounts = self.as_person(me, "/user/installations?per_page=100").await?.or_refused("list your accounts")?;
        let mut out = Vec::new();
        for i in list(&accounts, "installations").iter().filter(|i| i["suspended_at"].is_null()).filter_map(|i| i["id"].as_u64()) {
            for page in 1..=MAX_PAGES {
                let path = format!("/user/installations/{i}/repositories?per_page=100&page={page}");
                let repos = list(&self.as_person(me, &path).await?.or_refused("list your repositories")?, "repositories");
                let last = repos.len() < 100;
                for r in repos.iter().filter(|r| r["permissions"]["push"] == true && r["archived"] != true) {
                    let text = |key: &str| r[key].as_str().unwrap_or_default().to_string();
                    out.push(GithubRepoDto { repo: text("full_name"), private: r["private"] == true, default_branch: text("default_branch") });
                }
                if last {
                    break;
                }
            }
        }
        out.sort_by_key(|r| r.repo.to_lowercase());
        Ok(out)
    }

    /// The repository, if `me` can push to it and the App can reach it.
    async fn find(&self, me: &AuthUser, from: &ConnectRepo) -> ApiResult<Found> {
        let repo = check_repo(&from.repo)?;
        let a = self.as_person(me, &format!("/repos/{repo}")).await?;
        if !a.ok() || a.body["permissions"]["push"] != true {
            return Err(ApiError::Forbidden(format!("your GitHub account can't push to {repo}, or the GitHub App can't reach it")));
        }
        let id = a.body["id"].as_i64().ok_or_else(|| ApiError::Internal("a repository without an id".into()))?;
        let repo = check_repo(&a.text("full_name"))?.to_string();
        // A public one can be seen without.
        self.installation(&repo).await?;
        let branch = from.branch.as_deref().map(str::trim).filter(|b| !b.is_empty()).map_or_else(|| a.text("default_branch"), String::from);
        let branch = check_branch(&branch)?;
        if !self.as_person(me, &format!("/repos/{repo}/branches/{branch}")).await?.ok() {
            return Err(ApiError::BadRequest(format!("{repo} has no branch {branch}")));
        }
        Ok(Found { id, repo, branch })
    }

    // Apps.

    /// The app itself, not a preview, and its team.
    async fn app(&self, me: &AuthUser, name: &str) -> ApiResult<(app::Model, team::Model)> {
        let (a, t) = self.apps.access(me, name).await?;
        match &a.preview_name {
            Some(p) => Err(ApiError::Conflict(format!("{} is the preview {p}: connect its app", a.label))),
            None => Ok((a, t)),
        }
    }

    async fn connected(&self, a: &app::Model) -> ApiResult<github_repo::Model> {
        repo::of_app(&self.db, a.id).await?.ok_or_else(|| ApiError::NotFound(format!("{} isn't connected to a repository", a.label)))
    }

    pub async fn get(&self, me: &AuthUser, name: &str) -> ApiResult<AppGithub> {
        let (a, _) = self.app(me, name).await?;
        let Some(c) = repo::of_app(&self.db, a.id).await? else { return Ok(AppGithub { connected: None }) };
        let by = users::repo::by_id(&self.db, c.user_id).await?.map(|u| u.email);
        Ok(AppGithub {
            connected: Some(ConnectedRepo {
                url: format!("{}/{}", self.hub.site, c.repo),
                workflow: workflow::file(&a.name),
                repo: c.repo,
                branch: c.branch,
                path: c.path,
                build: c.build,
                previews: c.previews,
                pull_request: c.pull_request,
                by,
                since: c.created_at,
                used_at: c.used_at,
            }),
        })
    }

    pub async fn connect(&self, me: &AuthUser, name: &str, from: ConnectRepo) -> ApiResult<AppGithub> {
        // Who can push there can deploy from then on, whatever becomes of a
        // token this was asked with.
        me.require_own()?;
        let (a, _) = self.app(me, name).await?;
        let (path, build) = (check_path(&from.path)?, check_build(&from.build)?);
        let found = self.find(me, &from).await?;
        let tx = self.db.begin().await?;
        self.record_connected(&tx, me, &a, &found, Steps { path: &path, build: &build, previews: from.previews }).await?;
        tx.commit().await?;
        self.get(me, &a.name).await
    }

    async fn record_connected<C: sea_orm::ConnectionTrait>(
        &self,
        db: &C,
        me: &AuthUser,
        a: &app::Model,
        found: &Found,
        Steps { path, build, previews }: Steps<'_>,
    ) -> ApiResult<()> {
        let new = repo::New { app_id: a.id, repo_id: found.id, repo: &found.repo, branch: &found.branch, path, build, previews, user_id: me.id() };
        repo::connect(db, new).await?;
        let detail = format!("{} ({})", found.repo, found.branch);
        let e = Event { user_id: Some(me.id()), team_id: Some(a.team_id), app: Some(&a.name), action: "github.connect", detail };
        Ok(audit::record(db, e).await?)
    }

    pub async fn change(&self, me: &AuthUser, name: &str, req: ChangeRepo) -> ApiResult<AppGithub> {
        me.require_own()?;
        let (a, _) = self.app(me, name).await?;
        let c = self.connected(&a).await?;
        let branch = req.branch.as_deref().map(check_branch).transpose()?.unwrap_or(c.branch);
        let path = req.path.as_deref().map(check_path).transpose()?.unwrap_or(c.path);
        let previews = req.previews.unwrap_or(c.previews);
        let build = req.build.as_deref().map(check_build).transpose()?.unwrap_or_else(|| c.build.clone());
        if build != c.build {
            // The pull request with the workflow runs it in the repository,
            // with what its runs may use, before anyone has looked at it. So
            // it takes someone who could push it there themselves.
            let from = ConnectRepo { repo: c.repo.clone(), branch: Some(branch.clone()), path: String::new(), build: String::new(), previews };
            if self.find(me, &from).await?.id != c.repo_id {
                return Err(ApiError::Conflict(format!("{} is another repository now: connect the app again", c.repo)));
            }
        }
        let tx = self.db.begin().await?;
        repo::change(&tx, c.id, &branch, &path, &build, previews).await?;
        let built = match (build == c.build, build.is_empty()) {
            (true, _) => "",
            (_, true) => ", no build command any more",
            _ => ", another build command",
        };
        let detail = format!("{}: branch {branch}, folder {}, previews {}{built}", c.repo, if path.is_empty() { "/" } else { &path }, if previews { "on" } else { "off" });
        let e = Event { user_id: Some(me.id()), team_id: Some(a.team_id), app: Some(&a.name), action: "github.change", detail };
        audit::record(&tx, e).await?;
        tx.commit().await?;
        self.get(me, &a.name).await
    }

    pub async fn disconnect(&self, me: &AuthUser, name: &str) -> ApiResult<()> {
        let (a, _) = self.app(me, name).await?;
        let c = self.connected(&a).await?;
        let tx = self.db.begin().await?;
        repo::disconnect(&tx, c.id).await?;
        let e = Event { user_id: Some(me.id()), team_id: Some(a.team_id), app: Some(&a.name), action: "github.disconnect", detail: c.repo };
        audit::record(&tx, e).await?;
        Ok(tx.commit().await?)
    }

    /// Makes an app that is deployed from GitHub from the start.
    pub async fn import(&self, me: &AuthUser, req: ImportRepo) -> ApiResult<ImportedApp> {
        me.require_own()?;
        let (path, build) = (check_path(&req.from.path)?, check_build(&req.from.build)?);
        let label = req.name.trim();
        let found = self.find(me, &req.from).await?;
        // As with a first deploy.
        let _label = self.apps.lock(&format!("label:{label}")).await;
        let (existing, team, id) = self.apps.resolve(me, label, req.team.as_deref()).await?;
        if existing.is_some() {
            return Err(ApiError::Conflict(format!("{} has an app named {label} already: connect it in its settings, or choose another name", team.name)));
        }
        let _team = self.apps.lock(&format!("team:{}", team.id)).await;
        self.apps.quotas.check_new_app(&team).await?;
        let tx = self.db.begin().await?;
        let a = apps::repo::insert(&tx, &id, label, team.id).await?;
        self.record_connected(&tx, me, &a, &found, Steps { path: &path, build: &build, previews: req.from.previews }).await?;
        tx.commit().await?;
        Ok(ImportedApp { app: id })
    }

    // The workflow.

    /// Opens a pull request that adds the workflow, or brings it up to date.
    pub async fn pull_request(&self, me: &AuthUser, name: &str) -> ApiResult<WorkflowPullRequest> {
        let (a, _) = self.app(me, name).await?;
        let c = self.connected(&a).await?;
        if self.site.loopback() {
            let here = self.site.public_url();
            return Err(ApiError::Conflict(format!("GitHub can't reach this server at {here}: give it a domain first")));
        }
        // One at a time: two would undo each other's branch.
        let _one = self.apps.lock(&format!("github:{}", a.name)).await;
        let repo = c.repo.as_str();
        let installation = self.installation(repo).await?;
        // Only for this repository.
        let want = json!({ "repository_ids": [c.repo_id], "permissions": { "contents": "write", "pull_requests": "write", "workflows": "write" } });
        let token = self.as_app("POST", &format!("/app/installations/{installation}/access_tokens"), Some(want)).await?;
        let token = token.or_refused("give access to the repository")?["token"].as_str().unwrap_or_default().to_string();
        let ask = |method: &'static str, path: String, body: Option<Value>| {
            let token = token.clone();
            async move { self.hub.api(method, &format!("/repos/{repo}{path}"), Some(&token), body).await }
        };
        // A file's text and its hash, on a branch.
        let read = |path: String, branch: String| {
            let ask = &ask;
            async move {
                let f = ask("GET", format!("/contents/{path}?ref={branch}"), None).await?;
                if f.status == 404 {
                    return Ok::<_, ApiError>(None);
                }
                let sha = f.text("sha");
                let body = f.or_refused("show a file")?;
                let packed: String = body["content"].as_str().unwrap_or_default().split_whitespace().collect();
                let text = BASE64_STANDARD.decode(packed).ok().and_then(|b| String::from_utf8(b).ok()).unwrap_or_default();
                Ok(Some((text, sha)))
            }
        };

        let head = ask("GET", format!("/git/ref/heads/{}", c.branch), None).await?;
        if matches!(head.status, 404 | 409) {
            return Err(ApiError::Conflict(format!("{repo} has no branch {}: push to it first", c.branch)));
        }
        let head = head.or_refused("show the branch")?["object"]["sha"].as_str().unwrap_or_default().to_string();
        let pubspec = if c.path.is_empty() { "pubspec.yaml".to_string() } else { format!("{}/pubspec.yaml", c.path) };
        let pubspec = read(pubspec, c.branch.clone()).await?;
        let dart = self.live.platform().builds.into_iter().map(|b| b.dart).find(|d| !d.is_empty());
        let text = Workflow {
            app: &a.name,
            label: &a.label,
            api: &self.site.public_url(),
            branch: &c.branch,
            path: &c.path,
            build: &c.build,
            previews: c.previews,
            kind: Kind::of(pubspec.as_ref().map(|(t, _)| t.as_str())),
            dart: dart.as_deref(),
        }
        .text();
        let file = workflow::file(&a.name);
        let there = read(file.clone(), c.branch.clone()).await?;
        if there.as_ref().is_some_and(|(t, _)| *t == text) {
            repo::set_pull_request(&self.db, c.id, None).await?;
            return Ok(WorkflowPullRequest { url: None });
        }

        let branch = format!("dod/deploy-{}", a.name);
        let owner = repo.split('/').next().unwrap_or_default();
        let open = ask("GET", format!("/pulls?state=open&head={owner}:{branch}&base={}", c.branch), None).await?.or_refused("list pull requests")?;
        let open = open[0]["html_url"].as_str().map(String::from);
        if open.is_none() {
            // The branch may be left from an earlier one.
            let made = ask("POST", "/git/refs".into(), Some(json!({ "ref": format!("refs/heads/{branch}"), "sha": head }))).await?;
            let made = match made.status {
                422 => ask("PATCH", format!("/git/refs/heads/{branch}"), Some(json!({ "sha": head, "force": true }))).await?,
                _ => made,
            };
            made.or_refused("make a branch")?;
        }
        let on_branch = read(file.clone(), branch.clone()).await?;
        if on_branch.as_ref().is_none_or(|(t, _)| *t != text) {
            let message = format!("ci: Deploy {} to Dart on Demand", a.label);
            let mut body = json!({ "message": message, "content": BASE64_STANDARD.encode(&text), "branch": branch });
            if let Some((_, sha)) = on_branch {
                body["sha"] = sha.into();
            }
            ask("PUT", format!("/contents/{file}"), Some(body)).await?.or_refused("add the workflow")?;
        }
        let url = match open {
            Some(url) => url,
            None => {
                let verb = if there.is_some() { "Change how" } else { "Deploy" };
                let title = match there.is_some() {
                    true => format!("{verb} {} is deployed to Dart on Demand", a.label),
                    false => format!("{verb} {} to Dart on Demand", a.label),
                };
                let previews = if c.previews { " Each pull request gets a preview at an address of its own." } else { "" };
                let text = format!(
                    "Once this is merged, every push to `{}` deploys **{}**.{previews}\n\nThere is no secret to set: `{file}` proves to {} which repository it runs in.",
                    c.branch,
                    a.label,
                    self.site.public_url(),
                );
                let pull = json!({ "title": title, "head": branch, "base": c.branch, "body": text });
                let made = ask("POST", "/pulls".into(), Some(pull)).await?.or_refused("open the pull request")?;
                made["html_url"].as_str().unwrap_or_default().to_string()
            }
        };
        let tx = self.db.begin().await?;
        repo::set_pull_request(&tx, c.id, Some(url.clone())).await?;
        let e = Event { user_id: Some(me.id()), team_id: Some(a.team_id), app: Some(&a.name), action: "github.pull_request", detail: url.clone() };
        audit::record(&tx, e).await?;
        tx.commit().await?;
        Ok(WorkflowPullRequest { url: Some(url) })
    }

    // Runs.

    /// The key a token says it's signed with, from GitHub.
    async fn key(&self, kid: &str) -> ApiResult<Option<Key>> {
        let mut keys = self.keys.lock().await;
        let find = |all: &[Key]| all.iter().find(|k| k.kid == kid).cloned();
        if let Some((all, at)) = &*keys {
            let found = find(all);
            if at.elapsed() < if found.is_some() { KEYS_FOR } else { KEYS_AGAIN } {
                return Ok(found);
            }
        }
        #[derive(Deserialize)]
        struct Answer {
            keys: Vec<Value>,
        }
        let all: Answer = serde_json::from_value(self.hub.keys().await?).map_err(|e| ApiError::Internal(format!("GitHub's keys: {e}")))?;
        let all: Vec<Key> = all.keys.into_iter().filter_map(|k| serde_json::from_value(k).ok()).collect();
        let found = find(&all);
        *keys = Some((all, Instant::now()));
        Ok(found)
    }

    /// Trades what GitHub says about a workflow run for a token for the app
    /// it deploys.
    pub async fn run_token(&self, req: RunIdentity) -> ApiResult<RunToken> {
        let no = || ApiError::Forbidden("that isn't a valid identity of a GitHub Actions run, or it's over: start the run again".into());
        // Before anything is asked of GitHub for it.
        self.made().await?;
        let key = self.key(&jwt::key_id(&req.token).ok_or_else(no)?).await?.ok_or_else(no)?;
        let run = jwt::run(&req.token, &key, &self.hub.issuer, Utc::now().timestamp()).ok_or_else(no)?;
        let here = self.site.public_url();
        if run.aud.trim_end_matches('/') != here {
            return Err(ApiError::Forbidden(format!("the run asked for {}, and this server is {here}: set `api` to that in the workflow", run.aud)));
        }
        let repo_id: i64 = run.repository_id.parse().map_err(|_| no())?;
        let mut found = Vec::new();
        for c in repo::of_repo(&self.db, repo_id).await? {
            let Some(a) = apps::repo::by_id(&self.db, c.app_id).await? else { continue };
            if req.app.as_deref().is_none_or(|want| want == a.name || want == a.label) {
                found.push((c, a));
            }
        }
        // An id wins over what another team calls its app.
        if let Some(at) = found.iter().position(|(_, a)| req.app.as_deref() == Some(a.name.as_str())) {
            found = vec![found.swap_remove(at)];
        }
        let repo_name = check_repo(&run.repository)?;
        let what = req.app.as_deref().map_or("no app".to_string(), |a| format!("no app {a}"));
        let (c, a) = match found.len() {
            0 => return Err(ApiError::Forbidden(format!("{what} here is connected to {repo_name}: connect it in the app's settings in the console"))),
            1 => found.remove(0),
            _ => {
                let ids: Vec<_> = found.iter().map(|(_, a)| a.name.as_str()).collect();
                return Err(ApiError::Conflict(format!("{repo_name} is connected to several apps ({}): set `name` to one of them", ids.join(", "))));
            }
        };
        let previews_only = allowed(&c, &run).map_err(ApiError::Forbidden)?;
        let gone = || ApiError::Forbidden(format!("whoever connected {repo_name} isn't in {}'s team any more: connect it again in the app's settings", a.label));
        if teams::repo::role(&self.db, a.team_id, c.user_id).await?.is_none() {
            return Err(gone());
        }
        // Taken from the App since: it's over.
        self.installation(repo_name).await?;

        let new = token::generate();
        let expires_at = Utc::now() + RUN_FOR;
        let tx = self.db.begin().await?;
        // Disconnected meanwhile.
        if repo::of_app(&tx, a.id).await?.is_none_or(|now| now.id != c.id) {
            return Err(no());
        }
        let only = Only { team_id: a.team_id, app: Some(a.name.clone()) };
        let name = format!("GitHub {repo_name}");
        let t = tokens::repo::insert(&tx, c.user_id, &name, &new, Some(expires_at), RUN_SCOPES, None, Some(only)).await?;
        tokens::repo::for_run(&tx, t.id, c.id, previews_only).await?;
        repo::used(&tx, c.id, repo_name).await?;
        let branch = run.git_ref.trim_start_matches("refs/").trim_start_matches("heads/");
        let detail = format!("{repo_name}: {} of {branch} by {}{}", run.event_name, run.actor, if previews_only { ", previews only" } else { "" });
        let e = Event { user_id: Some(c.user_id), team_id: Some(a.team_id), app: Some(&a.name), action: "token.github", detail };
        audit::record(&tx, e).await?;
        tx.commit().await?;
        Ok(RunToken { token: new.raw, app: a.name, expires_at, previews_only })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_goes_into_the_workflow_is_plain() {
        for ok in ["me/shop", "my-org/My.App_2"] {
            assert!(check_repo(ok).is_ok(), "{ok}");
        }
        for bad in ["", "shop", "me/", "/shop", "me/shop/x", "me/..", "me/a b", "me/shop?x=1", "me/shop#"] {
            assert!(check_repo(bad).is_err(), "{bad}");
        }
        for ok in ["main", "release/1.x", "feat_a"] {
            assert_eq!(check_branch(ok).unwrap(), ok);
        }
        for bad in ["", "a b", "a\"]", "a\nb", "../x", "a//b", "-f", "${{ x }}"] {
            assert!(check_branch(bad).is_err(), "{bad}");
        }
        for (given, want) in [("", ""), (".", ""), ("./", ""), ("apps/server/", "apps/server"), ("./web", "web")] {
            assert_eq!(check_path(given).unwrap(), want, "{given}");
        }
        for bad in ["/etc", "../x", "a/../b", "a\"b", "a b"] {
            assert!(check_path(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_build_command_is_text_that_can_be_seen() {
        for (given, want) in [
            ("", ""), (" \n ", ""), ("  npm ci && npm run build ", "npm ci && npm run build"),
            ("if x; then\r\n\ty # z: \"'  \r\n\r\nfi\n", "if x; then\n\ty # z: \"'\n\nfi"),
        ] {
            assert_eq!(check_build(given).unwrap(), want, "{given:?}");
        }
        for bad in ["a\0b", "a\u{1b}[2K", "a\rb", "a\u{85}b", "a\u{2028}b", &"x".repeat(MOST_BUILD + 1)] {
            assert!(check_build(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn only_the_branch_deploys_the_app() {
        let mut c = github_repo::Model {
            id: 1, app_id: 1, repo_id: 7, repo: "me/shop".into(), branch: "main".into(), path: String::new(), build: String::new(), previews: true,
            pull_request: None, user_id: 1, created_at: Utc::now(), used_at: None,
        };
        let run = |event: &str, git_ref: &str| {
            let mut r = Run::default();
            (r.event_name, r.git_ref) = (event.into(), git_ref.into());
            r
        };
        for event in ["push", "workflow_dispatch", "schedule"] {
            assert_eq!(allowed(&c, &run(event, "refs/heads/main")), Ok(false), "{event}");
        }
        for (event, git_ref) in [
            ("pull_request", "refs/pull/7/merge"), ("pull_request", "refs/heads/main"), ("push", "refs/heads/feat"),
            ("push", "refs/tags/main"), ("push", "main"), ("workflow_dispatch", "refs/heads/main2"),
        ] {
            assert_eq!(allowed(&c, &run(event, git_ref)), Ok(true), "{event} {git_ref}");
        }
        // They run on the main branch, for what anyone may have sent
        for event in ["pull_request_target", "issue_comment", "workflow_run", "dynamic", ""] {
            assert!(allowed(&c, &run(event, "refs/heads/main")).is_err(), "{event}");
        }
        c.previews = false;
        assert_eq!(allowed(&c, &run("push", "refs/heads/main")), Ok(false));
        assert!(allowed(&c, &run("pull_request", "refs/pull/7/merge")).is_err());
    }
}
