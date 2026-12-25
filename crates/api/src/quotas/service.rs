use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use chrono::Utc;
use sea_orm::sea_query::OnConflict;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, QueryOrder, Set};
use store::bucket::{assets_key, build_key, libs_key, Bucket, Manifest};
use store::settings::{parse_settings, Limits, Maximums};

use super::model::{Quota, QuotasDto, TeamQuota, Used};
use crate::audit::{self, Event};
use crate::auth::AuthUser;
use crate::entity::{app, app_usage, asset_bundle, build, lib_bundle, team, team_quota, unused_file};
use crate::error::{blocking, ApiError, ApiResult};
use crate::teams::{Role, TeamService};

/// The row for teams without their own.
const DEFAULT: i64 = 0;
const MB: i64 = 1 << 20;
/// More would overflow in bytes.
const MOST: i64 = 1 << 40;

#[derive(Clone)]
pub struct QuotaService {
    db: DatabaseConnection,
    bucket: Arc<Bucket>,
    teams: TeamService,
    /// The memory an app gets that doesn't say, and the most any gets.
    memory: Option<u64>,
    maximums: Maximums,
}

/// What a node said an app stores and wrote this month.
pub struct Said {
    pub app: String,
    pub stored_bytes: u64,
    pub kv_writes: u64,
}

/// Apps whose teams are over a quota.
#[derive(Debug, Default, PartialEq)]
pub struct Held {
    /// They can't store more.
    pub full: Vec<String>,
    /// No KV writes until next month.
    pub no_writes: Vec<String>,
}

fn month() -> String {
    Utc::now().format("%Y-%m").to_string()
}

/// `1.5 GB` for people.
fn size(bytes: i64) -> String {
    match bytes as f64 / MB as f64 {
        mb if mb >= 1024.0 => format!("{:.1} GB", mb / 1024.0),
        mb => format!("{mb:.0} MB"),
    }
}

impl QuotaService {
    pub fn new(db: DatabaseConnection, bucket: Arc<Bucket>, teams: TeamService) -> QuotaService {
        QuotaService { db, bucket, teams, memory: Some(512 << 20), maximums: Maximums::default() }
    }

    /// `memory`: what an app gets that doesn't say (`RUNTIME_MEMORY`).
    pub fn with_limits(mut self, memory: Option<u64>, maximums: Maximums) -> QuotaService {
        (self.memory, self.maximums) = (memory, maximums);
        self
    }

    async fn own(&self, id: i64) -> ApiResult<Quota> {
        Ok(team_quota::Entity::find_by_id(id).one(&self.db).await?.map(Into::into).unwrap_or_default())
    }

    async fn limits(&self, team: i64) -> ApiResult<Quota> {
        Ok(self.own(team).await?.over(&self.own(DEFAULT).await?))
    }

    /// The most memory one copy of this app may use; None: no limit.
    fn memory_of(&self, settings: &str) -> Option<u64> {
        let defaults = Limits { memory: self.memory, ..Limits::default() };
        let mut limits = parse_settings(settings, &defaults).map(|s| s.limits).unwrap_or(defaults);
        self.maximums.hold(&mut limits);
        limits.memory
    }

    async fn live(&self, apps: &[app::Model]) -> ApiResult<HashMap<String, Manifest>> {
        let (b, names) = (self.bucket.clone(), apps.iter().map(|a| a.name.clone()).collect::<Vec<_>>());
        blocking(move || {
            let mut out = HashMap::new();
            for n in names {
                if let Some(m) = b.current(&n)? {
                    out.insert(n, m);
                }
            }
            Ok(out)
        })
        .await
    }

    /// Before `team` gets one more app.
    pub async fn check_new_app(&self, team: &team::Model) -> ApiResult<()> {
        let Some(max) = self.limits(team.id).await?.apps else { return Ok(()) };
        let n = crate::apps::repo::list(&self.db, vec![team.id]).await?.len() as i64;
        if n < max {
            return Ok(());
        }
        Err(over(format!("{} has {n} apps, and can have {max}", team.name), "delete one for good"))
    }

    /// Before a version with these settings goes live as `app`: the team's
    /// live apps together keep within its memory. Static sites (`settings`
    /// None) use none.
    pub async fn check_memory(&self, team: &team::Model, app: &str, settings: Option<&str>) -> ApiResult<()> {
        let (Some(max), Some(settings)) = (self.limits(team.id).await?.memory_mb, settings) else { return Ok(()) };
        let max = max * MB;
        let Some(new) = self.memory_of(settings) else {
            return Err(over(format!("{} has a memory quota ({})", team.name, size(max)), "set memory in app.toml, not \"none\""));
        };
        let apps = crate::apps::repo::list(&self.db, vec![team.id]).await?;
        let live = self.live(&apps).await?;
        let others = live.iter().filter(|(n, m)| *n != app && !m.is_static());
        let used: i64 = others.map(|(_, m)| self.memory_of(&m.settings).unwrap_or(0) as i64).sum();
        // A version that asks for no more than the live one is no change.
        let now = live.get(app).filter(|m| !m.is_static()).and_then(|m| self.memory_of(&m.settings));
        if used + new as i64 <= max || now.is_some_and(|now| new <= now) {
            return Ok(());
        }
        Err(over(
            format!("this app may use {}, and {}'s other apps {}: together at most {}", size(new as i64), team.name, size(used), size(max)),
            "lower memory in app.toml, or take an app offline",
        ))
    }

    /// Before `team` stores an upload of `bytes`.
    pub async fn check_upload(&self, team: &team::Model, bytes: u64) -> ApiResult<()> {
        let Some(max) = self.limits(team.id).await?.builds_mb else { return Ok(()) };
        let used = self.builds(team.id).await?;
        if used + bytes as i64 <= max * MB {
            return Ok(());
        }
        Err(over(
            format!("this upload is {}, and {}'s builds use {} of {}", size(bytes as i64), team.name, size(used), size(max * MB)),
            "delete old versions, which frees their room within a day",
        ))
    }

    /// The bytes of a team's builds and bundles, without those the daily
    /// cleanup found unused.
    async fn builds(&self, team: i64) -> ApiResult<i64> {
        let unused: HashSet<String> = unused_file::Entity::find().all(&self.db).await?.into_iter().map(|f| f.key).collect();
        let mut files = Vec::new();
        let builds = build::Entity::find().filter(build::Column::TeamId.eq(team)).all(&self.db).await?;
        files.extend(builds.into_iter().map(|f| (build_key(&f.sha256), f.size)));
        let assets = asset_bundle::Entity::find().filter(asset_bundle::Column::TeamId.eq(team)).all(&self.db).await?;
        files.extend(assets.into_iter().map(|f| (assets_key(&f.sha256), f.size)));
        let libs = lib_bundle::Entity::find().filter(lib_bundle::Column::TeamId.eq(team)).all(&self.db).await?;
        files.extend(libs.into_iter().map(|f| (libs_key(&f.sha256), f.size)));
        Ok(files.into_iter().filter(|(key, _)| !unused.contains(key)).map(|(_, size)| size).sum())
    }

    async fn used(&self, team: i64) -> ApiResult<Used> {
        let apps = crate::apps::repo::list(&self.db, vec![team]).await?;
        let live = self.live(&apps).await?;
        let (stored_bytes, kv_writes) = self.stored(&apps).await?;
        Ok(Used {
            apps: apps.len() as i64,
            memory_bytes: live.values().filter(|m| !m.is_static()).map(|m| self.memory_of(&m.settings).unwrap_or(0) as i64).sum(),
            builds_bytes: self.builds(team).await?,
            stored_bytes,
            kv_writes,
        })
    }

    /// Bytes these apps store, and their KV writes this month.
    async fn stored(&self, apps: &[app::Model]) -> ApiResult<(i64, i64)> {
        let ids: Vec<i64> = apps.iter().map(|a| a.id).collect();
        let rows = app_usage::Entity::find().filter(app_usage::Column::AppId.is_in(ids)).all(&self.db).await?;
        let month = month();
        let writes = rows.iter().filter(|r| r.month == month).map(|r| r.kv_writes).sum();
        Ok((rows.iter().map(|r| r.stored_bytes).sum(), writes))
    }

    async fn dto(&self, t: &team::Model, default: &Quota) -> ApiResult<TeamQuota> {
        let own = self.own(t.id).await?;
        Ok(TeamQuota { team: t.name.clone(), limits: own.over(default), own, used: self.used(t.id).await? })
    }

    pub async fn team(&self, me: &AuthUser, team: &str) -> ApiResult<TeamQuota> {
        let t = self.teams.access(me, team, Role::Member).await?;
        self.dto(&t, &self.own(DEFAULT).await?).await
    }

    pub async fn all(&self, me: &AuthUser) -> ApiResult<QuotasDto> {
        me.require_admin()?;
        let default = self.own(DEFAULT).await?;
        let mut teams = Vec::new();
        for t in team::Entity::find().order_by_asc(team::Column::Name).all(&self.db).await? {
            teams.push(self.dto(&t, &default).await?);
        }
        Ok(QuotasDto { default, teams })
    }

    /// Sets a team's own quotas, or without one the default.
    pub async fn set(&self, me: &AuthUser, team: Option<&str>, q: Quota) -> ApiResult<()> {
        me.require_admin()?;
        if let Some((name, n)) = q.fields().into_iter().find_map(|(f, v)| v.filter(|n| !(-1..=MOST).contains(n)).map(|n| (f, n))) {
            return Err(ApiError::BadRequest(format!("{name}: {n} is not a limit; give 0 or more, or -1 for none")));
        }
        let team = match team {
            Some(t) => Some(self.teams.access(me, t, Role::Member).await?),
            None => None,
        };
        let id = team.as_ref().map_or(DEFAULT, |t| t.id);
        let set: Vec<String> = q.fields().into_iter().filter_map(|(f, v)| v.map(|n| format!("{f} {n}"))).collect();
        let row = team_quota::ActiveModel {
            team_id: Set(id),
            apps: Set(q.apps),
            memory_mb: Set(q.memory_mb),
            builds_mb: Set(q.builds_mb),
            stored_mb: Set(q.stored_mb),
            kv_writes: Set(q.kv_writes),
        };
        use team_quota::Column::*;
        let replace = OnConflict::column(TeamId).update_columns([Apps, MemoryMb, BuildsMb, StoredMb, KvWrites]).to_owned();
        team_quota::Entity::insert(row).on_conflict(replace).exec_without_returning(&self.db).await?;
        let of = team.as_ref().map_or("every other team".to_string(), |t| t.name.clone());
        let detail = format!("{of}: {}", if set.is_empty() { "none of its own".into() } else { set.join(", ") });
        let e = Event { user_id: Some(me.id()), team_id: team.map(|t| t.id), app: None, action: "quota", detail };
        audit::record(&self.db, e).await?;
        Ok(())
    }

    /// Teams that reached a quota for stored data or KV writes: the team's
    /// id, which one, and what that means.
    pub async fn reached(&self) -> ApiResult<Vec<(i64, &'static str, String)>> {
        let quotas = team_quota::Entity::find().all(&self.db).await?;
        if quotas.iter().all(|q| q.stored_mb.is_none() && q.kv_writes.is_none()) {
            return Ok(Vec::new());
        }
        let quotas: HashMap<i64, Quota> = quotas.into_iter().map(|q| (q.team_id, q.into())).collect();
        let none = Quota::default();
        let default = quotas.get(&DEFAULT).unwrap_or(&none);
        let mut out = Vec::new();
        for t in crate::teams::repo::all(&self.db).await? {
            let limits = quotas.get(&t.id).unwrap_or(&none).over(default);
            if limits.stored_mb.is_none() && limits.kv_writes.is_none() {
                continue;
            }
            let (stored, writes) = self.stored(&crate::apps::repo::list(&self.db, vec![t.id]).await?).await?;
            // A quota of 0 is a way to say no, not something to run out of.
            if let Some(max) = limits.stored_mb.filter(|max| *max > 0 && stored >= max * MB) {
                out.push((t.id, "stored", format!("{} stores {} of {}: its apps can't store more.", t.name, size(stored), size(max * MB))));
            }
            if let Some(max) = limits.kv_writes.filter(|max| *max > 0 && writes >= *max) {
                out.push((t.id, "kv", format!("{} made its {max} KV writes for {} (UTC): its apps can't write until next month.", t.name, month())));
            }
        }
        Ok(out)
    }

    /// Keeps what a node said its apps use, and answers which of them must
    /// stop storing or writing.
    pub async fn held(&self, said: Vec<Said>) -> ApiResult<Held> {
        if said.is_empty() {
            return Ok(Held::default());
        }
        let month = month();
        let names: Vec<&str> = said.iter().map(|s| s.app.as_str()).collect();
        let apps = app::Entity::find().filter(app::Column::Name.is_in(names)).all(&self.db).await?;
        let by_name: HashMap<&str, &app::Model> = apps.iter().map(|a| (a.name.as_str(), a)).collect();
        let ids: Vec<i64> = apps.iter().map(|a| a.id).collect();
        let rows = app_usage::Entity::find().filter(app_usage::Column::AppId.is_in(ids)).all(&self.db).await?;
        let known: HashMap<i64, app_usage::Model> = rows.into_iter().map(|r| (r.app_id, r)).collect();
        let mut changed = Vec::new();
        for s in &said {
            let Some(a) = by_name.get(s.app.as_str()) else { continue };
            let row = app_usage::Model {
                app_id: a.id,
                stored_bytes: s.stored_bytes as i64,
                kv_writes: s.kv_writes as i64,
                month: month.clone(),
            };
            let used = known.get(&a.id);
            if used != Some(&row) && (used.is_some() || s.stored_bytes > 0 || s.kv_writes > 0) {
                changed.push(app_usage::ActiveModel {
                    app_id: Set(row.app_id),
                    stored_bytes: Set(row.stored_bytes),
                    kv_writes: Set(row.kv_writes),
                    month: Set(row.month),
                });
            }
        }
        if !changed.is_empty() {
            use app_usage::Column::*;
            let replace = OnConflict::column(AppId).update_columns([StoredBytes, KvWrites, Month]).to_owned();
            app_usage::Entity::insert_many(changed).on_conflict(replace).exec_without_returning(&self.db).await?;
        }

        let quotas = team_quota::Entity::find().all(&self.db).await?;
        if quotas.iter().all(|q| q.stored_mb.is_none() && q.kv_writes.is_none()) {
            return Ok(Held::default());
        }
        let quotas: HashMap<i64, Quota> = quotas.into_iter().map(|q| (q.team_id, q.into())).collect();
        let none = Quota::default();
        let default = quotas.get(&DEFAULT).unwrap_or(&none);
        let mut teams: BTreeMap<i64, Vec<&app::Model>> = BTreeMap::new();
        for a in &apps {
            teams.entry(a.team_id).or_default().push(a);
        }
        let mut held = Held::default();
        for (team, reported) in teams {
            let limits = quotas.get(&team).unwrap_or(&none).over(default);
            if limits.stored_mb.is_none() && limits.kv_writes.is_none() {
                continue;
            }
            let (stored, writes) = self.stored(&crate::apps::repo::list(&self.db, vec![team]).await?).await?;
            let names = || reported.iter().map(|a| a.name.clone());
            if limits.stored_mb.is_some_and(|max| stored >= max * MB) {
                held.full.extend(names());
            }
            if limits.kv_writes.is_some_and(|max| writes >= max) {
                held.no_writes.extend(names());
            }
        }
        Ok(held)
    }
}

fn over(what: String, instead: &str) -> ApiError {
    ApiError::Forbidden(format!("{what}. To go on, {instead}, or ask an admin for more"))
}
