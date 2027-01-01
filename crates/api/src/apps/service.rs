use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use axum::body::Body;
use futures_util::StreamExt;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, TransactionTrait};
use sha2::{Digest, Sha256};
use store::bucket::{assets_key, build_key, is_sha256, libs_key, AsPreview, Assets, Bucket, Built, Manifest};
use store::valid_name;
use store::settings::{parse_settings, Limits, Maximums};

use crate::changes::ChangeFeed;
use crate::work::WorkFeed;
use tokio::io::AsyncWriteExt;
use tokio::sync::OwnedMutexGuard;

use super::model::{
    AppDto, AssetsDto, BuildDto, BuildQuery, DeployRequest, DeployResult, EventDto, LibsDto, PreviewOf,
    RollbackResult, VersionDto,
};
use super::repo;
use crate::audit::{self, Event};
use crate::auth::{AuthUser, Only};
use crate::entity::{app, app_count, app_minute, app_output, request_log, team};
use crate::error::{blocking, ApiError, ApiResult};
use crate::quotas::QuotaService;
use crate::teams::{self, Role, TeamService};
use crate::{tokens, users};

#[derive(Clone)]
pub struct AppService {
    pub(super) db: DatabaseConnection,
    pub(super) bucket: Arc<Bucket>,
    pub(super) teams: TeamService,
    tmp_dir: PathBuf,
    max_build: u64,
    /// Where apps are reached, if known.
    site: crate::site::Site,
    /// One deploy, rollback or remove at a time per app.
    locks: Arc<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>>,
    /// Held for reading while a file in the bucket is looked for and used,
    /// for writing while one is deleted (`tidy`).
    pub(super) files: Arc<tokio::sync::RwLock<()>>,
    /// What a deploy can't ask more of.
    maximums: Maximums,
    pub(crate) quotas: QuotaService,
    /// Tells nodes about every change to what's live.
    changes: Arc<ChangeFeed>,
    /// Has a node check a version before it goes live.
    work: WorkFeed,
}

pub(super) fn check_name(name: &str) -> ApiResult<()> {
    if valid_name(name) {
        Ok(())
    } else {
        Err(ApiError::BadRequest(format!("bad app name {name:?}: use letters, digits, - and _ (at most 64)")))
    }
}

/// How long a new app's random suffix is: 36^6, about 2 billion.
const SUFFIX_LEN: usize = 6;

/// The first part of a new app's id: its label in lower case, with `-` for
/// anything but letters and digits, short enough for one DNS label (63)
/// with the suffix.
fn id_base(label: &str) -> String {
    let mut base = String::new();
    for c in label.chars() {
        if c.is_ascii_alphanumeric() {
            base.push(c.to_ascii_lowercase());
        } else if !base.ends_with('-') {
            base.push('-');
        }
    }
    let base: String = base.trim_matches('-').chars().take(63 - SUFFIX_LEN - 1).collect();
    let base = base.trim_end_matches('-');
    if base.is_empty() { "app".into() } else { base.to_string() }
}

/// Random lower-case letters and digits.
fn random_suffix() -> String {
    const ALPHABET: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
    let mut b = [0u8; SUFFIX_LEN];
    getrandom::fill(&mut b).expect("the OS random number generator failed");
    // 256 % 36 skews a few letters slightly, which doesn't matter here.
    b.iter().map(|x| ALPHABET[*x as usize % ALPHABET.len()] as char).collect()
}

/// For a token that is for one app only, asked for another or a new one.
fn other_app(name: &str) -> ApiError {
    ApiError::Forbidden(format!("this token is for one app only, and {name} isn't it"))
}

fn check_platform(field: &str, v: &str) -> ApiResult<()> {
    if v.len() <= 32 && v.chars().all(|c| c.is_ascii_alphanumeric() || ".-_+".contains(c)) {
        Ok(())
    } else {
        Err(ApiError::BadRequest(format!("{field}: {v:?} doesn't look like a {field}")))
    }
}

fn is_live(app: &app::Model) -> ApiError {
    ApiError::Conflict(format!("{} is live: take it offline first (`dod remove {}`)", app.name, app.label))
}

/// What a version goes live for.
pub(crate) struct Target<'a> {
    pub existing: Option<app::Model>,
    pub team: team::Model,
    /// The app's id, also when it's new.
    pub id: &'a str,
    pub label: String,
    pub preview: Option<AsPreview>,
    /// Added to the audit log's entry.
    pub note: String,
}

impl AppService {
    pub fn new(
        db: DatabaseConnection,
        bucket: Arc<Bucket>,
        teams: TeamService,
        tmp_dir: PathBuf,
        max_build: u64,
        site: crate::site::Site,
    ) -> AppService {
        let quotas = QuotaService::new(db.clone(), bucket.clone(), teams.clone());
        AppService { quotas, db, bucket, teams, tmp_dir, max_build, site, locks: Default::default(), files: Default::default(), maximums: Maximums::default(), changes: Default::default(), work: Default::default() }
    }

    /// The most any app may use (`RUNTIME_MAX_*`).
    pub fn with_maximums(mut self, memory: Option<u64>, maximums: Maximums) -> AppService {
        self.quotas = self.quotas.with_limits(memory, maximums.clone());
        self.maximums = maximums;
        self
    }

    /// What nodes wait on (`GET /v1/node/changes`).
    pub fn changes(&self) -> &ChangeFeed {
        &self.changes
    }

    /// What nodes do for the service (`GET /v1/node/work`).
    pub fn work(&self) -> &WorkFeed {
        &self.work
    }

    pub(crate) fn bucket(&self) -> Arc<Bucket> {
        self.bucket.clone()
    }

    /// Held while changing what's live for an app (deploy, rollback,
    /// remove, env), so two changes never interleave.
    pub(crate) async fn lock(&self, app: &str) -> OwnedMutexGuard<()> {
        let m = self.locks.lock().unwrap().entry(app.to_string()).or_default().clone();
        m.lock_owned().await
    }

    /// The app as it is now that its [`lock`](Self::lock) is held: a change
    /// that held it before may have given it new secrets. A conflict if it was
    /// deleted or moved to another team since it was looked up.
    pub(crate) async fn as_locked(&self, was: &app::Model) -> ApiResult<app::Model> {
        let now = repo::by_name(&self.db, &was.name).await?;
        let now = now.ok_or_else(|| ApiError::Conflict(format!("{} was just deleted", was.label)))?;
        if now.team_id != was.team_id {
            return Err(ApiError::Conflict(format!("{} was just moved to another team: try again", was.label)));
        }
        Ok(now)
    }

    /// The app and its team, if `me` may see it. `name` is the app's id
    /// (`shop-k3f9x2`), or its label (`shop`) in one of `me`'s teams; use
    /// the returned app's `name` from then on.
    pub(crate) async fn access(&self, me: &AuthUser, name: &str) -> ApiResult<(app::Model, team::Model)> {
        check_name(name)?;
        let not_found = || ApiError::NotFound(format!("you have no app named {name}"));
        if let Some(a) = repo::by_name(&self.db, name).await? {
            if let (true, Ok(t)) = (self.reaches(me, &a).await?, self.teams.access_id(me, a.team_id, Role::Member).await) {
                return Ok((a, t));
            }
        }
        let mine = self.teams.mine(me).await?;
        let mut found = Vec::new();
        for a in repo::by_label(&self.db, mine.iter().map(|(t, _)| t.id).collect(), name).await? {
            if self.reaches(me, &a).await? {
                found.push(a);
            }
        }
        match found.len() {
            0 => Err(not_found()),
            1 => {
                let a = found.remove(0);
                let t = self.teams.access_id(me, a.team_id, Role::Member).await.map_err(|_| not_found())?;
                Ok((a, t))
            }
            _ => Err(ApiError::Conflict(format!(
                "several of your teams have an app named {name}: use its id ({}), or deploy with --team",
                found.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", ")
            ))),
        }
    }

    /// The token reaches this app: also when it is a preview of the one app
    /// the token is for.
    async fn reaches(&self, me: &AuthUser, a: &app::Model) -> ApiResult<bool> {
        if me.reaches_app(&a.name) {
            return Ok(true);
        }
        let of = match a.preview_of {
            Some(id) => repo::by_id(&self.db, id).await?,
            None => None,
        };
        Ok(of.is_some_and(|of| me.reaches_app(&of.name)))
    }

    /// What it is a preview of, if it is one.
    async fn preview_of(&self, a: &app::Model) -> ApiResult<Option<PreviewOf>> {
        let Some(id) = a.preview_of else { return Ok(None) };
        let of = repo::by_id(&self.db, id).await?;
        Ok(of.map(|of| PreviewOf {
            app: of.name,
            label: of.label,
            name: a.preview_name.clone().unwrap_or_default(),
            shared_data: a.shared_data,
            expires_at: a.expires_at,
        }))
    }

    /// What a token for `team` or `app` reaches. The user must be in the
    /// team, admins too: such a token isn't an admin's.
    pub async fn only(&self, me: &AuthUser, team: Option<&str>, app: Option<&str>) -> ApiResult<Option<Only>> {
        let (t, app) = match (team, app) {
            (None, None) => return Ok(None),
            (Some(_), Some(_)) => return Err(ApiError::BadRequest("give a team or an app, not both".into())),
            (Some(t), None) => (self.teams.access(me, t, Role::Member).await?, None),
            (None, Some(a)) => {
                let (a, t) = self.access(me, a).await?;
                (t, Some(a.name))
            }
        };
        if !self.teams.mine(me).await?.iter().any(|(mine, _)| mine.id == t.id) {
            return Err(ApiError::Forbidden(format!("you're not in {}: a token for its apps takes a member", t.name)));
        }
        Ok(Some(Only { team_id: t.id, app }))
    }

    /// A new app's id: its label made fit for an address (lower case, `-`
    /// for `_`) and a random suffix, `shop-k3f9x2`, that no app has.
    pub(crate) async fn new_id(&self, label: &str) -> ApiResult<String> {
        let base = id_base(label);
        loop {
            let id = format!("{base}-{}", random_suffix());
            let (b, n) = (self.bucket.clone(), id.clone());
            let in_bucket = blocking(move || Ok(b.current(&n)?.is_some() || !b.versions(&n)?.is_empty())).await?;
            if !in_bucket && repo::by_name(&self.db, &id).await?.is_none() {
                return Ok(id);
            }
        }
    }

    pub(crate) async fn current(&self, name: &str) -> ApiResult<Option<Manifest>> {
        let (b, n) = (self.bucket.clone(), name.to_string());
        blocking(move || b.current(&n)).await
    }

    /// Where `name` is reached: its main domain if it has one, if the service knows its address pattern.
    pub(crate) fn url_of(&self, name: &str, live: Option<&Manifest>) -> Option<String> {
        let main = live.map(|m| m.main_domain.as_str()).filter(|d| !d.is_empty());
        self.site.app_url().map(|u| main.map_or_else(|| u.for_app(name), |d| u.for_domain(d)).url)
    }

    /// Gives `team` the apps in the bucket that no team owns yet (deployed
    /// straight to the bucket, before accounts): all of them, or `names`.
    /// From the server itself (`api app adopt`). Returns the names adopted.
    pub async fn adopt(&self, team: &str, names: Vec<String>) -> ApiResult<Vec<String>> {
        let t = teams::repo::by_name(&self.db, team).await?.ok_or_else(|| ApiError::NotFound(format!("no team {team}")))?;
        let b = self.bucket.clone();
        let in_bucket = blocking(move || b.apps()).await?;
        let wanted = if names.is_empty() { in_bucket.clone() } else { names };
        let mut adopted = Vec::new();
        for name in wanted {
            if !in_bucket.contains(&name) {
                return Err(ApiError::NotFound(format!("{name} is not in the bucket")));
            }
            if let Some(a) = repo::by_name(&self.db, &name).await? {
                if a.team_id != t.id {
                    return Err(ApiError::Conflict(format!("{name} already belongs to another team")));
                }
                continue;
            }
            repo::insert(&self.db, &name, &name, t.id).await?;
            let e = Event { user_id: None, team_id: Some(t.id), app: Some(&name), action: "app.adopt", detail: team.to_string() };
            audit::record(&self.db, e).await?;
            adopted.push(name);
        }
        Ok(adopted)
    }

    /// The apps of your teams. Admins too: they can open any app by name,
    /// but their list shows only their own.
    pub async fn list(&self, me: &AuthUser) -> ApiResult<Vec<AppDto>> {
        let mine = self.teams.mine(me).await?;
        let apps = repo::list(&self.db, mine.iter().map(|(t, _)| t.id).collect()).await?;
        let mut out = Vec::with_capacity(apps.len());
        for a in apps {
            if !self.reaches(me, &a).await? {
                continue;
            }
            let preview = self.preview_of(&a).await?;
            let team = teams::repo::by_id(&self.db, a.team_id).await?.map(|t| t.name).unwrap_or_default();
            let live = self.current(&a.name).await?;
            let url = self.url_of(&a.name, live.as_ref());
            let live = live.map(|m| VersionDto::of(&m, true));
            out.push(AppDto { name: a.name, label: a.label, team, live, url, runtime: None, preview });
        }
        self.name_deployers(out.iter_mut().filter_map(|a| a.live.as_mut()).collect()).await?;
        Ok(out)
    }

    pub async fn get(&self, me: &AuthUser, name: &str) -> ApiResult<AppDto> {
        let (a, t) = self.access(me, name).await?;
        let preview = self.preview_of(&a).await?;
        let live = self.current(&a.name).await?;
        let url = self.url_of(&a.name, live.as_ref());
        let mut live = live.map(|m| VersionDto::of(&m, true));
        self.name_deployers(live.iter_mut().collect()).await?;
        Ok(AppDto { name: a.name, label: a.label, team: t.name, live, url, runtime: None, preview })
    }

    pub async fn versions(&self, me: &AuthUser, name: &str) -> ApiResult<Vec<VersionDto>> {
        let (a, _) = self.access(me, name).await?;
        let (b, n) = (self.bucket.clone(), a.name);
        let (all, live) = blocking(move || Ok((b.versions(&n)?, b.current(&n)?))).await?;
        let live = live.map(|m| m.version);
        let mut all: Vec<_> = all.iter().map(|m| VersionDto::of(m, live.as_deref() == Some(m.version.as_str()))).collect();
        self.name_deployers(all.iter_mut().collect()).await?;
        Ok(all)
    }

    /// Fills in who deployed each version: the bucket only has their ids.
    pub(crate) async fn name_deployers(&self, versions: Vec<&mut VersionDto>) -> ApiResult<()> {
        let mut sources: Vec<_> = versions.into_iter().filter_map(|v| v.source.as_mut()).collect();
        let ids: std::collections::BTreeSet<i64> = sources.iter().filter_map(|s| s.by_id).collect();
        if ids.is_empty() {
            return Ok(());
        }
        let emails = users::repo::emails(&self.db, ids).await?;
        for s in &mut sources {
            s.by = s.by_id.and_then(|id| emails.get(&id).cloned());
        }
        Ok(())
    }

    pub async fn build(&self, me: &AuthUser, team: &str, sha: &str) -> ApiResult<BuildDto> {
        let t = self.teams.access(me, team, Role::Member).await?;
        // Asked before a deploy: it stays for that.
        let _files = self.files.read().await;
        let b = repo::build(&self.db, t.id, sha).await?;
        self.in_use(&build_key(sha)).await?;
        b.map(Into::into).ok_or_else(|| ApiError::NotFound(format!("{team} has no build {sha}")))
    }

    /// Stores an uploaded build: checks its size, hash and format, and puts
    /// it in the bucket. Uploading one the team has is a no-op.
    pub async fn upload(&self, me: &AuthUser, team: &str, sha: &str, q: BuildQuery, body: Body) -> ApiResult<BuildDto> {
        if !is_sha256(sha) {
            return Err(ApiError::BadRequest(format!("{sha:?}: want the build's sha256 in lowercase hex")));
        }
        check_platform("dart", &q.dart)?;
        check_platform("target", &q.target)?;
        let t = self.teams.access(me, team, Role::Member).await?;
        if let Ok(b) = self.build(me, team, sha).await {
            return Ok(b);
        }

        let tmp = self.receive(body, sha, ".aot", self.max_build, "builds").await?;
        store::bucket::check_snapshot(tmp.path()).map_err(|_| ApiError::BadRequest("that's not an AOT snapshot".into()))?;

        let _files = self.files.read().await;
        let _team = self.room_for(&t, tmp.path()).await?;
        self.in_use(&build_key(sha)).await?;
        let (b, path) = (self.bucket.clone(), tmp.path().to_path_buf());
        let (stored, size, _) = blocking(move || b.upload_build(&path)).await?;
        debug_assert_eq!(stored, sha);
        let (row, new) = repo::insert_build(&self.db, t.id, sha, size, &q.dart, &q.target).await?;
        let detail = format!("{} ({size} bytes, {} {})", &sha[..12], q.dart, q.target);
        if new {
            audit::record(&self.db, Event { user_id: Some(me.id()), team_id: Some(t.id), app: None, action: "build.upload", detail })
                .await?;
        }
        Ok(row.into())
    }

    /// Checks that the team has room for this upload. Hold what it returns
    /// until the upload is stored, so two at once don't both get the last
    /// room. Always after `files`, as a deploy does: the other way round, the
    /// two could wait for each other.
    async fn room_for(&self, team: &team::Model, upload: &std::path::Path) -> ApiResult<OwnedMutexGuard<()>> {
        let size = std::fs::metadata(upload).map_err(|e| ApiError::Internal(format!("{}: {e}", upload.display())))?.len();
        let guard = self.lock(&format!("team:{}", team.id)).await;
        self.quotas.check_upload(team, size).await?;
        Ok(guard)
    }

    /// Writes an upload to a temporary file, at most `max` bytes, and checks
    /// that its sha256 is `sha`.
    async fn receive(&self, body: Body, sha: &str, suffix: &str, max: u64, what: &str) -> ApiResult<tempfile::NamedTempFile> {
        let tmp = tempfile::Builder::new()
            .prefix("upload-")
            .suffix(suffix)
            .tempfile_in(&self.tmp_dir)
            .map_err(|e| ApiError::Internal(format!("{}: {e}", self.tmp_dir.display())))?;
        let mut file = tokio::fs::File::from_std(tmp.reopen().map_err(|e| ApiError::Internal(e.to_string()))?);
        let mut hash = Sha256::new();
        let mut size = 0u64;
        let mut stream = body.into_data_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| ApiError::BadRequest(format!("upload broke off: {e}")))?;
            size += chunk.len() as u64;
            if size > max {
                return Err(ApiError::TooLarge(format!("{what} can be at most {} MB", max >> 20)));
            }
            hash.update(&chunk);
            file.write_all(&chunk).await.map_err(|e| ApiError::Internal(e.to_string()))?;
        }
        file.flush().await.map_err(|e| ApiError::Internal(e.to_string()))?;
        drop(file);
        let got: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
        if got != sha {
            return Err(ApiError::BadRequest(format!("the upload's sha256 is {got}, not {sha}: it was changed or cut short")));
        }
        Ok(tmp)
    }

    pub async fn assets(&self, me: &AuthUser, team: &str, sha: &str) -> ApiResult<AssetsDto> {
        let t = self.teams.access(me, team, Role::Member).await?;
        let _files = self.files.read().await;
        let a = repo::assets(&self.db, t.id, sha).await?;
        self.in_use(&assets_key(sha)).await?;
        a.map(Into::into).ok_or_else(|| ApiError::NotFound(format!("{team} has no assets {sha}")))
    }

    /// Stores an uploaded bundle of static files: checks its size and hash,
    /// unpacks it to check every file, and puts it in the bucket. Uploading
    /// one the team has is a no-op.
    pub async fn upload_assets(&self, me: &AuthUser, team: &str, sha: &str, body: Body) -> ApiResult<AssetsDto> {
        if !is_sha256(sha) {
            return Err(ApiError::BadRequest(format!("{sha:?}: want the bundle's sha256 in lowercase hex")));
        }
        let t = self.teams.access(me, team, Role::Member).await?;
        if let Ok(a) = self.assets(me, team, sha).await {
            return Ok(a);
        }
        let (tmp, files) = self.receive_bundle(body, sha, &store::assets::ASSETS, "assets").await?;
        let _files = self.files.read().await;
        let _team = self.room_for(&t, tmp.path()).await?;
        self.in_use(&assets_key(sha)).await?;
        let (b, path) = (self.bucket.clone(), tmp.path().to_path_buf());
        let (_, size, _) = blocking(move || b.upload_assets(&path)).await?;
        let (row, new) = repo::insert_assets(&self.db, t.id, sha, size, files).await?;
        let detail = format!("assets {} ({files} files, {size} bytes)", &sha[..12]);
        if new {
            audit::record(&self.db, Event { user_id: Some(me.id()), team_id: Some(t.id), app: None, action: "assets.upload", detail })
                .await?;
        }
        Ok(row.into())
    }

    pub async fn libs(&self, me: &AuthUser, team: &str, sha: &str) -> ApiResult<LibsDto> {
        let t = self.teams.access(me, team, Role::Member).await?;
        let _files = self.files.read().await;
        let l = repo::libs(&self.db, t.id, sha).await?;
        self.in_use(&libs_key(sha)).await?;
        l.map(Into::into).ok_or_else(|| ApiError::NotFound(format!("{team} has no native libraries {sha}")))
    }

    /// Stores an uploaded bundle of native libraries, checked like static
    /// files. Uploading one the team has is a no-op.
    pub async fn upload_libs(&self, me: &AuthUser, team: &str, sha: &str, body: Body) -> ApiResult<LibsDto> {
        if !is_sha256(sha) {
            return Err(ApiError::BadRequest(format!("{sha:?}: want the bundle's sha256 in lowercase hex")));
        }
        let t = self.teams.access(me, team, Role::Member).await?;
        if let Ok(l) = self.libs(me, team, sha).await {
            return Ok(l);
        }
        let (tmp, files) = self.receive_bundle(body, sha, &store::assets::LIBS, "native libraries").await?;
        let _files = self.files.read().await;
        let _team = self.room_for(&t, tmp.path()).await?;
        self.in_use(&libs_key(sha)).await?;
        let (b, path) = (self.bucket.clone(), tmp.path().to_path_buf());
        let (_, size, _) = blocking(move || b.upload_libs(&path)).await?;
        let (row, new) = repo::insert_libs(&self.db, t.id, sha, size, files).await?;
        let detail = format!("native libraries {} ({files} files, {size} bytes)", &sha[..12]);
        if new {
            audit::record(&self.db, Event { user_id: Some(me.id()), team_id: Some(t.id), app: None, action: "libs.upload", detail })
                .await?;
        }
        Ok(row.into())
    }

    /// Receives a bundle (see [`Self::receive`]) and unpacks it once within
    /// `caps`, so a bundle a node would refuse never deploys. Returns it and
    /// how many files it holds.
    async fn receive_bundle(
        &self,
        body: Body,
        sha: &str,
        caps: &'static store::assets::Caps,
        what: &str,
    ) -> ApiResult<(tempfile::NamedTempFile, usize)> {
        let tmp = self.receive(body, sha, ".tar", caps.max_tar(), caps.what).await?;
        let (path, dir) = (tmp.path().to_path_buf(), self.tmp_dir.clone());
        let checked = tokio::task::spawn_blocking(move || {
            let check = tempfile::Builder::new().prefix("bundle-").tempdir_in(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            let files = check.path().join("files");
            Ok(match store::assets::unpack_with(&path, &files, caps) {
                Ok(p) if caps.what == store::assets::ASSETS.what => store::rules::check(&files).map(|_| p),
                Ok(p) => Ok(p),
                Err(e) => Err(e.rsplit_once(": ").map_or(e.as_str(), |(_, why)| why).to_string()),
            })
        })
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .map_err(ApiError::Internal)?;
        let files = checked
            .map_err(|e: String| ApiError::BadRequest(format!("bad {what}: {e}")))?
            .files;
        Ok((tmp, files))
    }

    /// The app `name` if `me` has it, else the team that would get a new app
    /// called that, and the app's id (a new, unused one for a new app).
    /// With `team`, `name` is what that team calls the app: a team can
    /// always have its own app by any name. Without, it's an app's id or
    /// what one of `me`'s teams calls it, and a new app goes to `me`'s only
    /// team.
    pub(crate) async fn resolve(
        &self,
        me: &AuthUser,
        name: &str,
        team: Option<&str>,
    ) -> ApiResult<(Option<app::Model>, team::Model, String)> {
        check_name(name)?;
        let t = match team {
            Some(w) => self.teams.access(me, w, Role::Member).await?,
            None => match self.access(me, name).await {
                Ok((a, t)) => {
                    let id = a.name.clone();
                    return Ok((Some(a), t, id));
                }
                Err(ApiError::NotFound(_)) => self.teams.default_for(me).await?,
                Err(e) => return Err(e),
            },
        };
        // What the team calls it, or the id of one of its apps.
        let by_id = repo::by_name(&self.db, name).await?.filter(|a| a.team_id == t.id);
        if let Some(a) = repo::by_label(&self.db, vec![t.id], name).await?.pop().or(by_id) {
            if !self.reaches(me, &a).await? {
                return Err(other_app(name));
            }
            let id = a.name.clone();
            return Ok((Some(a), t, id));
        }
        // An app of its own isn't there yet, so this would be another.
        if me.only.as_ref().is_some_and(|o| o.app.is_some()) {
            return Err(other_app(name));
        }
        let id = self.new_id(name).await?;
        Ok((None, t, id))
    }

    /// Makes an uploaded build live as `name`. The first deploy of a name
    /// gives it to the team.
    pub async fn deploy(&self, me: &AuthUser, name: &str, req: DeployRequest) -> ApiResult<DeployResult> {
        check_name(name)?;
        self.check_settings(&req.settings)?;
        // Two first deploys of one label wait for each other, as do any two
        // changes to one app.
        let _label = self.lock(&format!("label:{name}")).await;
        let (existing, team, id) = self.resolve(me, name, req.team.as_deref()).await?;
        if let Some(PreviewOf { label, name, .. }) = match &existing {
            Some(a) => self.preview_of(a).await?,
            None => None,
        } {
            return Err(ApiError::Conflict(format!("that's the preview {name} of {label}: deploy it with `dod deploy --preview {name}`")));
        }
        let label = existing.as_ref().map_or(name, |a| a.label.as_str()).to_string();
        self.publish(me, Target { existing, team, id: &id, label, preview: None, note: String::new() }, req).await
    }

    fn check_settings(&self, settings: &str) -> ApiResult<()> {
        parse_settings(settings, &Limits::default()).map_err(|e| ApiError::BadRequest(format!("settings: {e}")))?;
        self.maximums.check(settings).map_err(ApiError::BadRequest)
    }

    /// Makes a version live for an app or a preview. Hold the lock of its
    /// label.
    pub(crate) async fn publish(&self, me: &AuthUser, to: Target<'_>, req: DeployRequest) -> ApiResult<DeployResult> {
        self.check_settings(&req.settings)?;
        let source = req.source.checked(me.id()).map_err(ApiError::BadRequest)?;
        let Target { existing, team, id: name, label, preview, note } = to;
        let _guard = self.lock(name).await;
        let existing = match existing {
            Some(was) => Some(self.as_locked(&was).await?),
            None => None,
        };
        let files = self.files.read().await;
        let wanted = [(Some(&req.build).filter(|b| !b.is_empty()), build_key as fn(&str) -> String), (req.assets.as_ref(), assets_key), (req.libs.as_ref(), libs_key)];
        for (sha, key) in wanted {
            if let Some(sha) = sha {
                self.in_use(&key(sha)).await?;
            }
        }
        // No build: a static site, only its files.
        let build = match req.build.as_str() {
            "" if req.assets.is_none() => {
                return Err(ApiError::BadRequest("give a build, or static files for a static site".into()))
            }
            "" => None,
            sha => Some(
                repo::build(&self.db, team.id, sha)
                    .await?
                    .ok_or_else(|| ApiError::NotFound(format!("{} has no build {sha}: upload it first", team.name)))?,
            ),
        };

        let assets = match &req.assets {
            Some(sha) => {
                let a = repo::assets(&self.db, team.id, sha)
                    .await?
                    .ok_or_else(|| ApiError::NotFound(format!("{} has no assets {sha}: upload them first", team.name)))?;
                Some(Assets { sha: a.sha256, size: a.size as u64 })
            }
            None => None,
        };
        let libs = match &req.libs {
            Some(sha) => {
                let l = repo::libs(&self.db, team.id, sha).await?.ok_or_else(|| {
                    ApiError::NotFound(format!("{} has no native libraries {sha}: upload them first", team.name))
                })?;
                Some(Assets { sha: l.sha256, size: l.size as u64 })
            }
            None => None,
        };
        let (b, n, settings) = (self.bucket.clone(), name.to_string(), req.settings.clone());
        let built = build.as_ref().map(|b| Built { dart: b.dart.clone(), target: b.target.clone() }).unwrap_or_default();
        let (sha, size) = build.map(|b| (b.sha256, b.size as u64)).unwrap_or_default();
        let secrets = existing.as_ref().map_or(0, |a| a.secrets_rev as u64);
        let note = if source.note.is_empty() { note } else { format!("{note}: {}", source.note) };
        let ready = blocking(move || {
            b.prepare(&n, &sha, size, &settings, &built, Some(secrets), assets.as_ref(), libs.as_ref(), preview.as_ref())
        })
        .await?;
        let ready = Manifest { source: Some(source), ..ready };
        // Its files are off the list of unused ones, so they stay for days
        // without the lock: nobody else has to wait for the check.
        drop(files);
        if req.check && !ready.is_static() {
            self.work.check(&ready).await?;
        }
        // Two deploys of one team at once don't both get its last room.
        let _team = self.lock(&format!("team:{}", team.id)).await;
        if existing.is_none() {
            self.quotas.check_new_app(&team).await?;
        }
        self.quotas.check_memory(&team, name, (!ready.is_static()).then_some(ready.settings.as_str())).await?;
        // Its row first: an app that is live always has a team.
        let new = match existing {
            None => Some(repo::insert(&self.db, name, &label, team.id).await?),
            Some(_) => None,
        };
        let b = self.bucket.clone();
        let published = blocking(move || b.make_live(ready)).await;
        let d = match published {
            Ok(d) => d,
            Err(e) => {
                // The name is free again, unless the bucket has the app after all.
                let (b, n) = (self.bucket.clone(), name.to_string());
                if let (Some(a), Ok(None)) = (new, blocking(move || b.current(&n)).await) {
                    repo::delete(&self.db, a.id).await?;
                }
                return Err(e);
            }
        };
        self.changes.changed(name);
        let previous = d.previous.map(|p| p.version);
        let detail = match &previous {
            Some(p) => format!("{} (was {p})", d.manifest.version),
            None => d.manifest.version.clone(),
        } + &note;
        audit::record(&self.db, Event { user_id: Some(me.id()), team_id: Some(team.id), app: Some(name), action: "deploy", detail })
            .await?;
        let url = self.url_of(name, Some(&d.manifest));
        Ok(DeployResult { app: name.into(), label, team: team.name, version: d.manifest.version, previous, created: new.is_some(), url })
    }

    pub async fn rollback(&self, me: &AuthUser, name: &str, to: Option<String>) -> ApiResult<RollbackResult> {
        let (app, team) = self.access(me, name).await?;
        let _guard = self.lock(&app.name).await;
        let app = self.as_locked(&app).await?;
        let name = app.name.as_str();
        let (b, n) = (self.bucket.clone(), name.to_string());
        let (versions, current) = blocking(move || Ok((b.versions(&n)?, b.current(&n)?))).await?;
        let cur = current.as_ref().map(|m| m.version.clone());
        let target = match &to {
            Some(v) => store::bucket::pick_version(&versions, v)
                .map_err(ApiError::BadRequest)?
                .ok_or_else(|| ApiError::NotFound(format!("{name} has no version {v}")))?,
            None => store::bucket::version_before(&versions, cur.as_deref())
                .ok_or_else(|| ApiError::Conflict(format!("{name} has no earlier version to roll back to")))?,
        };
        let version = target.version.clone();
        let _team = self.lock(&format!("team:{}", team.id)).await;
        self.quotas.check_memory(&team, name, (!target.is_static()).then_some(target.settings.as_str())).await?;
        let (b, n, v) = (self.bucket.clone(), name.to_string(), version.clone());
        // Secrets don't roll back: the app keeps its current ones.
        let secrets = app.secrets_rev as u64;
        blocking(move || b.rollback(&n, Some(&v), Some(secrets))).await?;
        self.changes.changed(name);
        let detail = match &cur {
            Some(p) => format!("{version} (was {p})"),
            None => version.clone(),
        };
        audit::record(&self.db, Event { user_id: Some(me.id()), team_id: Some(team.id), app: Some(name), action: "rollback", detail })
            .await?;
        Ok(RollbackResult { app: name.into(), version, previous: cur })
    }

    /// Has the nodes that run the app start it again: a new process, which
    /// takes over like a new version's does.
    pub async fn restart(&self, me: &AuthUser, name: &str) -> ApiResult<(app::Model, Manifest)> {
        let (app, team) = self.access(me, name).await?;
        let _guard = self.lock(&app.name).await;
        let app = self.as_locked(&app).await?;
        let (b, n) = (self.bucket.clone(), app.name.clone());
        let live = blocking(move || match b.current(&n)? {
            Some(m) if m.is_static() => Ok(Some(m)),
            _ => b.restart(&n),
        })
        .await?
        .ok_or_else(|| ApiError::Conflict(format!("{} is not live: deploy it, or roll back to bring it back", app.label)))?;
        if live.is_static() {
            return Err(ApiError::Conflict(format!("{} is a static site: it has no process to restart", app.label)));
        }
        self.changes.changed(&app.name);
        let e = Event { user_id: Some(me.id()), team_id: Some(team.id), app: Some(&app.name), action: "restart", detail: live.version.clone() };
        audit::record(&self.db, e).await?;
        Ok((app, live))
    }

    /// Deletes everything an offline app stored: its KV stores, durable
    /// objects and queues.
    pub async fn erase(&self, me: &AuthUser, name: &str) -> ApiResult<()> {
        let (app, team) = self.access(me, name).await?;
        let name = app.name.as_str();
        // No deploy meanwhile: what it stores after one is new.
        let _guard = self.lock(name).await;
        let (b, n) = (self.bucket.clone(), name.to_string());
        if !blocking(move || b.erase(&n)).await? {
            return Err(ApiError::Conflict(format!("{name} is live: take it offline first (`dod remove {}`)", app.label)));
        }
        self.changes.changed(name);
        let e = Event { user_id: Some(me.id()), team_id: Some(team.id), app: Some(name), action: "erase", detail: String::new() };
        audit::record(&self.db, e).await?;
        Ok(())
    }

    /// Takes the app offline; it keeps its name, versions and data.
    pub async fn remove(&self, me: &AuthUser, name: &str) -> ApiResult<()> {
        let (app, team) = self.access(me, name).await?;
        let name = app.name.as_str();
        let _guard = self.lock(name).await;
        let (b, n) = (self.bucket.clone(), name.to_string());
        if !blocking(move || b.remove(&n)).await? {
            return Err(ApiError::Conflict(format!("{name} is not live")));
        }
        self.changes.changed(name);
        let e = Event { user_id: Some(me.id()), team_id: Some(team.id), app: Some(name), action: "remove", detail: String::new() };
        audit::record(&self.db, e).await?;
        Ok(())
    }

    /// Deletes a version that isn't live. Its files go some days later, if
    /// no other version uses them.
    pub async fn delete_version(&self, me: &AuthUser, name: &str, version: &str) -> ApiResult<()> {
        let (app, team) = self.access(me, name).await?;
        let name = app.name.as_str();
        let _guard = self.lock(name).await;
        let (b, n) = (self.bucket.clone(), name.to_string());
        let versions = blocking(move || b.versions(&n)).await?;
        let version = store::bucket::pick_version(&versions, version)
            .map_err(ApiError::BadRequest)?
            .ok_or_else(|| ApiError::NotFound(format!("{name} has no version {version}")))?
            .version
            .clone();
        let (b, n, v) = (self.bucket.clone(), name.to_string(), version.clone());
        if !blocking(move || b.delete_version(&n, &v)).await? {
            return Err(ApiError::Conflict(format!("version {version} is live: deploy or roll back to another one first")));
        }
        let e = Event { user_id: Some(me.id()), team_id: Some(team.id), app: Some(name), action: "version.delete", detail: version };
        audit::record(&self.db, e).await?;
        Ok(())
    }

    /// Deletes an offline app for good, by an owner of its team: its
    /// versions, secrets, logs and what it stored. What's left are its
    /// entries in the audit log, and the marks for nodes to delete their
    /// copies.
    pub async fn delete(&self, me: &AuthUser, name: &str) -> ApiResult<()> {
        let (app, team) = self.access(me, name).await?;
        // A preview is anyone's who can deploy one.
        if app.preview_of.is_none() {
            self.teams.access_id(me, team.id, Role::Owner).await?;
        }
        if self.current(&app.name).await?.is_some() {
            return Err(is_live(&app));
        }
        for p in repo::previews(&self.db, app.id).await? {
            self.delete_preview(Some(me.id()), &p).await?;
        }
        self.wipe(Some(me.id()), &app, "app.delete").await
    }

    /// Takes a preview offline and deletes it for good. `by`: None when its
    /// time was over.
    pub(crate) async fn delete_preview(&self, by: Option<i64>, p: &app::Model) -> ApiResult<()> {
        {
            let _guard = self.lock(&p.name).await;
            // Deployed again just now: it stays.
            let now = repo::by_id(&self.db, p.id).await?;
            if by.is_none() && now.is_none_or(|now| now.expires_at != p.expires_at) {
                return Ok(());
            }
            let (b, n) = (self.bucket.clone(), p.name.clone());
            if blocking(move || b.remove(&n)).await? {
                self.changes.changed(&p.name);
            }
        }
        self.wipe(by, p, "preview.delete").await
    }

    /// Deletes an offline app and all it has.
    async fn wipe(&self, by: Option<i64>, app: &app::Model, action: &'static str) -> ApiResult<()> {
        let name = app.name.as_str();
        let _guard = self.lock(name).await;
        let (b, n) = (self.bucket.clone(), name.to_string());
        if !blocking(move || b.delete_app(&n)).await? {
            return Err(is_live(app));
        }
        self.changes.changed(name);
        // Its row last (with its secrets): until then this can run again.
        let db = self.db.begin().await?;
        request_log::Entity::delete_many().filter(request_log::Column::App.eq(name)).exec(&db).await?;
        app_minute::Entity::delete_many().filter(app_minute::Column::App.eq(name)).exec(&db).await?;
        app_count::Entity::delete_many().filter(app_count::Column::App.eq(name)).exec(&db).await?;
        app_output::Entity::delete_many().filter(app_output::Column::App.eq(name)).exec(&db).await?;
        tokens::repo::delete_for_app(&db, name).await?;
        repo::delete(&db, app.id).await?;
        let e = Event { user_id: by, team_id: Some(app.team_id), app: Some(name), action, detail: app.label.clone() };
        audit::record(&db, e).await?;
        db.commit().await?;
        Ok(())
    }

    pub async fn events(&self, me: &AuthUser, name: &str) -> ApiResult<Vec<EventDto>> {
        let (app, _) = self.access(me, name).await?;
        let events = audit::for_app(&self.db, &app.name, 100).await?;
        let mut emails: HashMap<i64, String> = HashMap::new();
        let mut out = Vec::with_capacity(events.len());
        for e in events {
            let by = match e.user_id {
                Some(id) => match emails.get(&id) {
                    Some(m) => Some(m.clone()),
                    None => {
                        let m = users::repo::by_id(&self.db, id).await?.map(|u| u.email);
                        if let Some(m) = &m {
                            emails.insert(id, m.clone());
                        }
                        m
                    }
                },
                None => None,
            };
            out.push(EventDto { at: e.at, action: e.action, detail: e.detail, by });
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::{id_base, random_suffix, SUFFIX_LEN};

    #[test]
    fn ids_fit_in_an_address() {
        assert_eq!(id_base("shop"), "shop");
        assert_eq!(id_base("Dart_Frog__Hello"), "dart-frog-hello");
        assert_eq!(id_base("_x_"), "x");
        assert_eq!(id_base("___"), "app");
        let long = id_base(&"a".repeat(64));
        assert_eq!(long.len() + 1 + SUFFIX_LEN, 63, "one DNS label");
        let s = random_suffix();
        assert!(s.len() == SUFFIX_LEN && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()), "{s}");
        assert_ne!(random_suffix(), s);
    }
}
