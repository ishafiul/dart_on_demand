//! Renaming an app, moving it to another team, and every team's apps for
//! admins.

use std::collections::{HashMap, HashSet};

use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, TransactionTrait};
use store::bucket::Manifest;

use super::model::{AppDto, ChangeApp};
use super::repo;
use super::service::{check_name, AppService};
use crate::audit::{self, Event};
use crate::auth::AuthUser;
use crate::entity::{app, asset_bundle, build, lib_bundle, team};
use crate::error::{blocking, ApiError, ApiResult};
use crate::teams::model::{TeamApp, TeamOverview};
use crate::teams::{self, Role};
use crate::tokens;

/// The hashes of what versions run: builds, static files, native libraries.
#[derive(Default)]
struct Files {
    builds: HashSet<String>,
    assets: HashSet<String>,
    libs: HashSet<String>,
}

impl Files {
    fn add(&mut self, m: &Manifest) {
        if !m.is_static() {
            self.builds.insert(m.build.clone());
        }
        self.assets.extend(Some(&m.assets).filter(|sha| !sha.is_empty()).cloned());
        self.libs.extend(Some(&m.libs).filter(|sha| !sha.is_empty()).cloned());
    }
}

impl AppService {
    /// Renames the app, or gives it to another team. Its id stays, and so
    /// does all that goes by it: its address, versions, secrets, domains,
    /// logs and what it stored.
    pub async fn change(&self, me: &AuthUser, name: &str, req: ChangeApp) -> ApiResult<AppDto> {
        let (a, from) = self.access(me, name).await?;
        self.teams.access_id(me, from.id, Role::Owner).await?;
        if let Some(preview) = &a.preview_name {
            return Err(ApiError::Conflict(format!("{preview} is a preview: it can't be renamed or moved")));
        }
        if req.team.is_some() && !repo::previews(&self.db, a.id).await?.is_empty() {
            return Err(ApiError::Conflict(format!("{} has previews: delete them before you move it", a.label)));
        }
        let label = req.label.as_deref().map_or(a.label.as_str(), str::trim).to_string();
        check_name(&label)?;
        // Like a first deploy there, which any member can do.
        let to = match &req.team {
            Some(t) => self.teams.access(me, t, Role::Member).await?,
            None => from.clone(),
        };
        if label == a.label && to.id == from.id {
            return self.get(me, &a.name).await;
        }
        // In the order a deploy takes them.
        let _label = self.lock(&format!("label:{label}")).await;
        let _guard = self.lock(&a.name).await;
        let _files = self.files.read().await;
        let _team = self.lock(&format!("team:{}", to.id)).await;
        if repo::by_name(&self.db, &a.name).await?.as_ref() != Some(&a) {
            return Err(ApiError::Conflict(format!("{} was just changed: try again", a.label)));
        }
        if repo::by_label(&self.db, vec![to.id], &label).await?.iter().any(|other| other.id != a.id) {
            return Err(ApiError::Conflict(format!("{} already has an app named {label}: give this one another name", to.name)));
        }
        let versions = match to.id == from.id {
            true => Vec::new(),
            false => self.check_room(&a, &to).await?,
        };
        let others = match to.id == from.id {
            true => Files::default(),
            false => self.files_of_others(&a).await?,
        };

        let db = self.db.begin().await?;
        repo::change(&db, a.id, &label, to.id).await?;
        let by = Some(me.id());
        if label != a.label {
            let detail = format!("{} to {label}", a.label);
            audit::record(&db, Event { user_id: by, team_id: Some(to.id), app: Some(&a.name), action: "app.rename", detail }).await?;
        }
        if to.id != from.id {
            give_uploads(&db, &versions, &others, from.id, to.id).await?;
            tokens::repo::move_app(&db, &a.name, to.id).await?;
            let detail = format!("from {} to {}", from.name, to.name);
            audit::record(&db, Event { user_id: by, team_id: Some(to.id), app: Some(&a.name), action: "app.move", detail }).await?;
            // For the log of the team that no longer has it.
            let detail = format!("{} to {}", a.name, to.name);
            audit::record(&db, Event { user_id: by, team_id: Some(from.id), app: None, action: "app.move", detail }).await?;
        }
        db.commit().await?;
        drop((_label, _guard, _files, _team));
        self.get(me, &a.name).await
    }

    /// Checks that `to`'s quotas have room for the app. Returns its versions.
    async fn check_room(&self, a: &app::Model, to: &team::Model) -> ApiResult<Vec<Manifest>> {
        let (b, n) = (self.bucket.clone(), a.name.clone());
        let (versions, live) = blocking(move || Ok((b.versions(&n)?, b.current(&n)?))).await?;
        self.quotas.check_new_app(to).await?;
        let live = live.filter(|m| !m.is_static());
        self.quotas.check_memory(to, &a.name, live.as_ref().map(|m| m.settings.as_str())).await?;
        let (mut seen, mut bytes) = (HashSet::new(), 0);
        for m in &versions {
            if !m.is_static() && seen.insert(&m.build) && repo::build(&self.db, to.id, &m.build).await?.is_none() {
                bytes += m.size;
            }
            if !m.assets.is_empty() && seen.insert(&m.assets) && repo::assets(&self.db, to.id, &m.assets).await?.is_none() {
                bytes += m.assets_size;
            }
            if !m.libs.is_empty() && seen.insert(&m.libs) && repo::libs(&self.db, to.id, &m.libs).await?.is_none() {
                bytes += m.libs_size;
            }
        }
        if bytes > 0 {
            self.quotas.check_upload(to, bytes).await?;
        }
        Ok(versions)
    }

    /// What the versions of its team's other apps run.
    async fn files_of_others(&self, a: &app::Model) -> ApiResult<Files> {
        let apps = repo::list(&self.db, vec![a.team_id]).await?;
        let (b, id) = (self.bucket.clone(), a.id);
        blocking(move || {
            let mut files = Files::default();
            for other in apps.iter().filter(|o| o.id != id) {
                b.versions(&other.name)?.iter().for_each(|m| files.add(m));
            }
            Ok(files)
        })
        .await
    }

    /// Every team with its apps, for admins.
    pub async fn all_teams(&self, me: &AuthUser) -> ApiResult<Vec<TeamOverview>> {
        me.require_admin()?;
        let b = self.bucket.clone();
        let live = blocking(move || b.live()).await?;
        let live: HashMap<&str, &Manifest> = live.iter().map(|m| (m.app.as_str(), m)).collect();
        let mut out = Vec::new();
        for t in teams::repo::all(&self.db).await? {
            let mut people = teams::repo::members(&self.db, t.id).await?;
            people.retain(|(m, _)| !m.pending);
            let apps = repo::list(&self.db, vec![t.id]).await?;
            let since = |name: &str| live.get(name).and_then(|m| chrono::DateTime::from_timestamp(m.deployed_at as i64, 0));
            out.push(TeamOverview {
                name: t.name,
                created_at: t.created_at,
                members: people.len() as u64,
                owners: people.into_iter().filter(|(m, _)| Role::parse(&m.role) == Role::Owner).map(|(_, u)| u.email).collect(),
                apps: apps.into_iter().map(|a| TeamApp { live_since: since(&a.name), name: a.name, label: a.label }).collect(),
            });
        }
        Ok(out)
    }
}

/// The uploads these versions run are the new team's from now on, for its
/// deploys and its quota. The old team keeps those its other apps run.
async fn give_uploads<C: sea_orm::ConnectionTrait>(db: &C, versions: &[Manifest], others: &Files, from: i64, to: i64) -> ApiResult<()> {
    let mut moved = Files::default();
    for m in versions {
        moved.add(m);
        if !m.is_static() {
            repo::insert_build(db, to, &m.build, m.size, &m.dart, &m.target).await?;
        }
        if !m.assets.is_empty() {
            let files = repo::assets(db, from, &m.assets).await?.map_or(0, |a| a.files as usize);
            repo::insert_assets(db, to, &m.assets, m.assets_size, files).await?;
        }
        if !m.libs.is_empty() {
            let files = repo::libs(db, from, &m.libs).await?.map_or(0, |l| l.files as usize);
            repo::insert_libs(db, to, &m.libs, m.libs_size, files).await?;
        }
    }
    let left = |moved: &HashSet<String>, others: &HashSet<String>| moved.difference(others).cloned().collect::<Vec<_>>();
    let (b, a, l) = (left(&moved.builds, &others.builds), left(&moved.assets, &others.assets), left(&moved.libs, &others.libs));
    build::Entity::delete_many().filter(build::Column::TeamId.eq(from)).filter(build::Column::Sha256.is_in(b)).exec(db).await?;
    asset_bundle::Entity::delete_many()
        .filter(asset_bundle::Column::TeamId.eq(from))
        .filter(asset_bundle::Column::Sha256.is_in(a))
        .exec(db)
        .await?;
    lib_bundle::Entity::delete_many().filter(lib_bundle::Column::TeamId.eq(from)).filter(lib_bundle::Column::Sha256.is_in(l)).exec(db).await?;
    Ok(())
}
