use chrono::{DateTime, Duration, Utc};
use sea_orm::DatabaseConnection;
use store::bucket::AsPreview;

use super::model::{DeployPreview, PreviewDeployed, PreviewDto, DAYS, MOST_DAYS};
use crate::apps::model::{DeployRequest, DeploySource, DeployResult, VersionDto};
use crate::apps::repo;
use crate::apps::service::{AppService, Target};
use crate::auth::AuthUser;
use crate::entity::{app, team};
use crate::error::{ApiError, ApiResult};
use crate::secrets::SecretService;

/// The most previews one app may have.
const MOST: usize = 50;
const LONGEST: usize = 30;

#[derive(Clone)]
pub struct PreviewService {
    db: DatabaseConnection,
    apps: AppService,
    secrets: SecretService,
}

fn check_preview(name: &str) -> ApiResult<()> {
    let ok = (1..=LONGEST).contains(&name.len())
        && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !name.starts_with('-')
        && !name.ends_with('-');
    match ok {
        true => Ok(()),
        false => Err(ApiError::BadRequest(format!(
            "bad preview name {name:?}: use lower-case letters, digits and - (at most {LONGEST}), like pr-12"
        ))),
    }
}

/// What a preview is called among its team's apps: `shop--pr-12`, at most
/// 64 characters.
fn label(app: &str, preview: &str) -> String {
    let app: String = app.chars().take(64 - 2 - preview.len()).collect();
    format!("{app}--{preview}")
}

impl PreviewService {
    pub fn new(db: DatabaseConnection, apps: AppService, secrets: SecretService) -> PreviewService {
        PreviewService { db, apps, secrets }
    }

    /// The app itself, not a preview.
    async fn app(&self, me: &AuthUser, name: &str) -> ApiResult<(app::Model, team::Model)> {
        let (a, t) = self.apps.access(me, name).await?;
        match &a.preview_name {
            Some(p) => Err(ApiError::Conflict(format!("{} is the preview {p} itself: give its app", a.label))),
            None => Ok((a, t)),
        }
    }

    async fn find(&self, of: &app::Model, preview: &str) -> ApiResult<app::Model> {
        let all = repo::previews(&self.db, of.id).await?;
        let found = all.into_iter().find(|p| p.preview_name.as_deref() == Some(preview));
        found.ok_or_else(|| ApiError::NotFound(format!("{} has no preview {preview}", of.label)))
    }

    pub async fn list(&self, me: &AuthUser, name: &str) -> ApiResult<Vec<PreviewDto>> {
        let (a, _) = self.app(me, name).await?;
        let mut out = Vec::new();
        for p in repo::previews(&self.db, a.id).await? {
            let live = self.apps.current(&p.name).await?;
            out.push(PreviewDto {
                url: self.apps.url_of(&p.name, live.as_ref()),
                live: live.map(|m| VersionDto::of(&m, true)),
                preview: p.preview_name.unwrap_or_default(),
                app: p.name,
                label: p.label,
                shared_data: p.shared_data,
                expires_at: p.expires_at,
            });
        }
        self.apps.name_deployers(out.iter_mut().filter_map(|p| p.live.as_mut()).collect()).await?;
        Ok(out)
    }

    pub async fn deploy(&self, me: &AuthUser, name: &str, req: DeployPreview) -> ApiResult<PreviewDeployed> {
        let preview = req.preview;
        check_preview(&preview)?;
        if me.previews_only && req.shared_data {
            return Err(ApiError::Forbidden(
                "a preview from a pull request can't use the app's data: whoever opened it could read and change that. Leave out share-data".into(),
            ));
        }
        let days = req.days.unwrap_or(DAYS);
        if !(1..=MOST_DAYS).contains(&days) {
            return Err(ApiError::BadRequest(format!("a preview can stay for 1 to {MOST_DAYS} days, got {days}")));
        }
        let (of, team) = self.app(me, name).await.map_err(|e| match e {
            ApiError::NotFound(_) => ApiError::NotFound(format!("you have no app named {name}: deploy it once before you make previews of it")),
            e => e,
        })?;
        let label = label(&of.label, &preview);
        let _label = self.apps.lock(&format!("label:{label}")).await;
        let (p, new) = match self.find(&of, &preview).await {
            Ok(p) => (p, false),
            Err(ApiError::NotFound(_)) => (self.add(&of, &team, &label, &preview).await?, true),
            Err(e) => return Err(e),
        };
        let expires_at = Utc::now() + Duration::days(days.into());
        let live = DeployRequest {
            build: req.build,
            settings: req.settings,
            team: None,
            assets: req.assets,
            libs: req.libs,
            check: req.check,
            source: req.source,
        };
        let done = self.fill_and_publish(me, &of, team, p.clone(), live, req.shared_data, expires_at).await;
        match done {
            Ok((mut deployed, missing_env)) => {
                deployed.created = new;
                Ok(PreviewDeployed { deployed, preview, expires_at, missing_env })
            }
            Err(e) => {
                // One that never went live isn't left behind.
                if new && self.apps.current(&p.name).await.is_ok_and(|m| m.is_none()) {
                    self.apps.delete_preview(Some(me.id()), &p).await?;
                }
                Err(e)
            }
        }
    }

    async fn add(&self, of: &app::Model, team: &team::Model, label: &str, preview: &str) -> ApiResult<app::Model> {
        // As with a first deploy: two at once don't both get the last room.
        let _team = self.apps.lock(&format!("team:{}", team.id)).await;
        self.apps.quotas.check_new_app(team).await?;
        if repo::previews(&self.db, of.id).await?.len() >= MOST {
            return Err(ApiError::Conflict(format!("{} has {MOST} previews, the most an app can have: delete some", of.label)));
        }
        if !repo::by_label(&self.db, vec![team.id], label).await?.is_empty() {
            return Err(ApiError::Conflict(format!("{} has an app named {label}: give the preview another name", team.name)));
        }
        let id = self.apps.new_id(label).await?;
        Ok(repo::insert_preview(&self.db, &id, label, of, preview).await?)
    }

    #[allow(clippy::too_many_arguments)]
    async fn fill_and_publish(
        &self,
        me: &AuthUser,
        of: &app::Model,
        team: team::Model,
        p: app::Model,
        req: DeployRequest,
        shared: bool,
        expires_at: DateTime<Utc>,
    ) -> ApiResult<(DeployResult, Vec<String>)> {
        let (p, missing) = self.secrets.fill_preview(me.id(), of, p, shared).await?;
        // Before it goes live: from then on it surely goes away again.
        let p = repo::keep_preview(&self.db, p.id, expires_at, shared).await?;
        let (id, label) = (p.name.clone(), p.label.clone());
        let preview = Some(AsPreview { kv_of: shared.then(|| of.name.clone()) });
        let to = Target { existing: Some(p), team, id: &id, label, preview, note: String::new() };
        Ok((self.apps.publish(me, to, req).await?, missing))
    }

    pub async fn delete(&self, me: &AuthUser, name: &str, preview: &str) -> ApiResult<()> {
        let (of, _) = self.app(me, name).await?;
        let p = self.find(&of, preview).await?;
        let _label = self.apps.lock(&format!("label:{}", p.label)).await;
        self.apps.delete_preview(Some(me.id()), &p).await
    }

    /// Makes what the preview runs live for its app.
    pub async fn promote(&self, me: &AuthUser, name: &str, preview: &str) -> ApiResult<DeployResult> {
        let (of, team) = self.app(me, name).await?;
        let p = self.find(&of, preview).await?;
        let live = self.apps.current(&p.name).await?;
        let m = live.ok_or_else(|| ApiError::Conflict(format!("the preview {preview} is offline: deploy it again")))?;
        let some = |sha: String| Some(sha).filter(|s| !s.is_empty());
        let req = DeployRequest {
            build: m.build,
            settings: m.settings,
            team: None,
            assets: some(m.assets),
            libs: some(m.libs),
            // It runs as the preview already.
            check: false,
            source: DeploySource::of(m.source.unwrap_or_default()),
        };
        let _label = self.apps.lock(&format!("label:{}", of.label)).await;
        let (id, label) = (of.name.clone(), of.label.clone());
        let to = Target { existing: Some(of), team, id: &id, label, preview: None, note: format!(", from the preview {preview}") };
        self.apps.publish(me, to, req).await
    }

    /// Deletes the previews whose time is over. Returns how many.
    pub async fn drop_over(&self, now: DateTime<Utc>) -> ApiResult<usize> {
        let over = repo::over(&self.db, now).await?;
        for p in &over {
            let _label = self.apps.lock(&format!("label:{}", p.label)).await;
            self.apps.delete_preview(None, p).await?;
        }
        Ok(over.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        for ok in ["pr-12", "a", "2x", &"a".repeat(30)] {
            assert!(check_preview(ok).is_ok(), "{ok}");
        }
        for bad in ["", "-a", "a-", "PR", "a_b", "a/b", &"a".repeat(31)] {
            assert!(check_preview(bad).is_err(), "{bad}");
        }
        assert_eq!(label("shop", "pr-12"), "shop--pr-12");
        assert_eq!(label(&"s".repeat(64), "pr-12").len(), 64);
        assert!(store::valid_name(&label("shop", "pr-12")));
    }
}
