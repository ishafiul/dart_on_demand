use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use sea_orm::DatabaseConnection;
use store::{newer, release};

use super::model::UpdatesDto;
use crate::audit::{self, Event};
use crate::auth::AuthUser;
use crate::entity::node;
use crate::error::{ApiError, ApiResult};
use crate::live::LiveService;
use crate::settings;

const TARGET: &str = "update_target";
/// When the target was set (RFC 3339): a new start of the same release is a
/// new request, so a machine whose update failed tries again.
const TARGET_AT: &str = "update_target_at";

/// A machine has this long to come back with the new release, before the next
/// one gets its turn.
const TURN: Duration = Duration::from_secs(600);

/// How often the latest release is checked, and again after a failed check.
const CHECK_EVERY: Duration = Duration::from_secs(3600);
const RETRY_EVERY: Duration = Duration::from_secs(600);
/// A check asked for so soon after the last one gets that one's answer.
const CHECK_AT_MOST_EVERY: chrono::Duration = chrono::Duration::seconds(30);

#[derive(Clone, Debug, Default)]
pub struct UpdateConfig {
    /// `owner/name` on GitHub whose latest release is checked
    /// (`API_RELEASES_REPO`); None: no checks (`API_UPDATE_CHECK=off`).
    pub repo: Option<String>,
    /// This service's own release.
    pub current: String,
}

#[derive(Default)]
struct Latest {
    version: Option<String>,
    checked_at: Option<DateTime<Utc>>,
    error: Option<String>,
}

#[derive(Clone)]
pub struct UpdateService {
    db: DatabaseConnection,
    live: LiveService,
    cfg: Arc<UpdateConfig>,
    latest: Arc<Mutex<Latest>>,
    /// The machine that updates now, to which request, and since when.
    turn: Arc<Mutex<Option<(i64, String, Instant)>>>,
}

impl UpdateService {
    pub fn new(db: DatabaseConnection, live: LiveService, cfg: UpdateConfig) -> UpdateService {
        UpdateService { db, live, cfg: Arc::new(cfg), latest: Default::default(), turn: Default::default() }
    }

    pub fn with_config(mut self, cfg: UpdateConfig) -> UpdateService {
        self.cfg = Arc::new(cfg);
        self
    }

    /// Checks the latest release now, then every hour.
    pub fn watch(&self) {
        let Some(repo) = self.cfg.repo.clone() else { return };
        let me = self.clone();
        tokio::spawn(async move {
            loop {
                let wait = match me.check(&repo).await {
                    Ok(()) => CHECK_EVERY,
                    Err(e) => {
                        tracing::warn!("checking for a newer release: {e}");
                        RETRY_EVERY
                    }
                };
                tokio::time::sleep(wait).await;
            }
        });
    }

    /// Asks `https://github.com/<repo>/releases/latest`, which redirects to
    /// the latest release's page: no API rate limit, which servers on shared
    /// addresses run into.
    async fn check(&self, repo: &str) -> Result<(), String> {
        let url = format!("https://github.com/{repo}/releases/latest");
        let got = tokio::task::spawn_blocking(move || {
            let agent: ureq::Agent = ureq::Agent::config_builder()
                .timeout_global(Some(Duration::from_secs(20)))
                .max_redirects(0)
                .http_status_as_error(false)
                .build()
                .into();
            let r = agent.get(&url).header("user-agent", "dod-deploy-service").call().map_err(|e| format!("{url}: {e}"))?;
            let to = r.headers().get("location").and_then(|l| l.to_str().ok()).unwrap_or_default().to_string();
            match (r.status().as_u16(), to.rsplit_once("/releases/tag/")) {
                (300..=399, Some((_, tag))) if release(tag).is_some() => Ok(tag.to_string()),
                (300..=399, _) => Err(format!("{url} sent to {to:?}, not a release")),
                (s, _) => Err(format!("{url} answered {s}")),
            }
        })
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r);
        let mut l = self.latest.lock().unwrap();
        l.checked_at = Some(Utc::now());
        match got {
            Ok(v) => {
                l.version = Some(v);
                l.error = None;
                Ok(())
            }
            Err(e) => {
                l.error = Some(e.clone());
                Err(e)
            }
        }
    }

    /// For tests: as if a check found `version`.
    pub fn set_latest(&self, version: &str) {
        let mut l = self.latest.lock().unwrap();
        l.version = Some(version.to_string());
        l.checked_at = Some(Utc::now());
    }

    async fn target(&self) -> ApiResult<Option<(String, String)>> {
        let v = settings::get(&self.db, TARGET).await?;
        let at = settings::get(&self.db, TARGET_AT).await?;
        Ok(v.zip(at))
    }

    pub async fn get(&self, me: &AuthUser) -> ApiResult<UpdatesDto> {
        me.require_admin()?;
        self.dto().await
    }

    /// Looks for a newer release now. One that fails says why in its answer.
    pub async fn check_now(&self, me: &AuthUser) -> ApiResult<UpdatesDto> {
        me.require_admin()?;
        let Some(repo) = &self.cfg.repo else {
            return Err(ApiError::Conflict("checks for newer releases are off on this server (API_UPDATE_CHECK)".into()));
        };
        let last = self.latest.lock().unwrap().checked_at;
        if last.is_none_or(|t| Utc::now() - t >= CHECK_AT_MOST_EVERY) {
            if let Err(e) = self.check(repo).await {
                tracing::warn!("checking for a newer release: {e}");
            }
        }
        self.dto().await
    }

    async fn dto(&self) -> ApiResult<UpdatesDto> {
        let target = self.target().await?;
        let l = self.latest.lock().unwrap();
        Ok(UpdatesDto {
            current: self.cfg.current.clone(),
            available: l.version.as_deref().is_some_and(|v| newer(v, &self.cfg.current)),
            latest: l.version.clone(),
            checked_at: l.checked_at,
            check_error: l.error.clone(),
            target_set_at: target.as_ref().and_then(|(_, at)| DateTime::parse_from_rfc3339(at).ok()).map(|d| d.to_utc()),
            target: target.map(|(v, _)| v),
        })
    }

    /// Starts updating every machine to `version`, which must be the latest
    /// release and newer than this service's.
    pub async fn start(&self, me: &AuthUser, version: &str) -> ApiResult<UpdatesDto> {
        me.require_admin()?;
        let latest = self.latest.lock().unwrap().version.clone();
        if latest.as_deref() != Some(version) {
            return Err(ApiError::BadRequest(format!(
                "{version} isn't the latest release{}",
                latest.map(|l| format!(" ({l} is)")).unwrap_or_default()
            )));
        }
        if !newer(version, &self.cfg.current) {
            return Err(ApiError::Conflict(format!("this server runs {} already, nothing newer to update to", self.cfg.current)));
        }
        settings::set(&self.db, TARGET, Some(version)).await?;
        settings::set(&self.db, TARGET_AT, Some(&Utc::now().to_rfc3339())).await?;
        let e = Event { user_id: Some(me.id()), team_id: None, app: None, action: "update", detail: format!("every machine to {version}") };
        audit::record(&self.db, e).await?;
        self.dto().await
    }

    pub async fn stop(&self, me: &AuthUser) -> ApiResult<UpdatesDto> {
        me.require_admin()?;
        if let Some((v, _)) = self.target().await? {
            settings::set(&self.db, TARGET, None).await?;
            settings::set(&self.db, TARGET_AT, None).await?;
            let e = Event { user_id: Some(me.id()), team_id: None, app: None, action: "update.stop", detail: v };
            audit::record(&self.db, e).await?;
        }
        self.dto().await
    }

    /// Ends the update to `target` once every machine runs it. One that is
    /// offline is waited for; one that never joined isn't.
    async fn finish(&self, target: &str) -> ApiResult<()> {
        if newer(target, &self.cfg.current) {
            return Ok(());
        }
        let done = |n: &node::Model| match self.live.node(&n.name) {
            Some(l) => !newer(target, &l.version),
            // Not heard from since this service started.
            None => n.last_seen_at.is_none(),
        };
        if crate::nodes::repo::all(&self.db).await?.iter().all(done) {
            settings::set(&self.db, TARGET, None).await?;
            settings::set(&self.db, TARGET_AT, None).await?;
            tracing::info!("every machine runs {target}: the update is done");
        }
        Ok(())
    }

    /// What to tell a node that reports `version`: the release to update to
    /// and the request's id, or None. Never to the release it runs or an
    /// older one. One at a time, so the others take its requests meanwhile,
    /// and the main node only once every other online node runs it.
    pub async fn instruction(&self, n: &node::Model, version: &str, can_update: bool) -> ApiResult<Option<(String, String)>> {
        let Some((target, at)) = self.target().await? else { return Ok(None) };
        if !newer(&target, version) {
            self.finish(&target).await?;
            return Ok(None);
        }
        if n.main {
            for other in crate::nodes::repo::all(&self.db).await? {
                if other.main {
                    continue;
                }
                let behind = self.live.node(&other.name).is_some_and(|l| l.online && newer(&target, &l.version));
                if behind {
                    return Ok(None);
                }
            }
        }
        // Only those that follow an instruction take a turn.
        if !can_update {
            return Ok(Some((target, at)));
        }
        let held = || self.turn.lock().unwrap().clone().filter(|(id, of, since)| *id != n.id && *of == at && since.elapsed() < TURN);
        let holder = held().map(|(id, _, _)| id);
        if let Some(id) = holder {
            let all = crate::nodes::repo::all(&self.db).await?;
            let busy = all.iter().find(|o| o.id == id).and_then(|o| self.live.node(&o.name)).is_some_and(|l| {
                let failed = l.update_status.as_deref().is_some_and(|s| s.starts_with(&format!("failed {target}")));
                newer(&target, &l.version) && !failed
            });
            if busy {
                return Ok(None);
            }
        }
        let mut turn = self.turn.lock().unwrap();
        match &*turn {
            Some((id, of, _)) if *id == n.id && *of == at => {}
            // Another one took it meanwhile.
            Some((id, of, _)) if *of == at && Some(*id) != holder && *id != n.id => return Ok(None),
            _ => *turn = Some((n.id, at.clone(), Instant::now())),
        }
        Ok(Some((target, at)))
    }
}
