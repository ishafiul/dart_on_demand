use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use sea_orm::{ConnectionTrait, DatabaseConnection, DbErr, TransactionTrait};
use store::settings::RESERVED_ENV;

use super::crypto::{DataKey, MasterKey};
use super::model::{EnvChange, EnvChanged, EnvVar, NodeEnv};
use super::repo;
use crate::apps::{self, AppService};
use crate::audit::{self, Event};
use crate::auth::{AuthNode, AuthUser};
use crate::entity::app;
use crate::error::{blocking, ApiError, ApiResult};
use crate::users;

/// The setting that counts how often the env key was replaced.
const GENERATION: &str = "env_key_generation";

/// Per app.
const MAX_VARS: u64 = 200;
const MAX_VALUE: usize = 32 << 10;

#[derive(Clone)]
pub struct SecretService {
    db: DatabaseConnection,
    master: Arc<MasterKey>,
    apps: AppService,
}

async fn generation<C: ConnectionTrait>(db: &C) -> Result<u64, DbErr> {
    Ok(crate::settings::get(db, GENERATION).await?.and_then(|g| g.parse().ok()).unwrap_or(0))
}

/// Replaces the key that opens secrets sealed in the bucket. Called in the
/// transaction that removes a node, which keeps the old key: from then on
/// the others get the new one, and [`SecretService::seal_missing`] seals
/// everything again with it.
pub async fn replace_env_key<C: ConnectionTrait>(db: &C) -> Result<(), DbErr> {
    let next = generation(db).await? + 1;
    crate::settings::set(db, GENERATION, Some(&next.to_string())).await
}

/// `DATABASE_URL`, `api_key`: what a shell accepts, and not one the
/// runtime sets.
fn check_var(name: &str) -> ApiResult<()> {
    let mut chars = name.chars();
    let ok = name.len() <= 128
        && chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !ok {
        return Err(ApiError::BadRequest(format!("{name:?}: env names are letters, digits and _, not starting with a digit")));
    }
    if RESERVED_ENV.contains(&name) {
        return Err(ApiError::BadRequest(format!("{name} is set by the runtime")));
    }
    Ok(())
}

impl SecretService {
    pub fn new(db: DatabaseConnection, master: MasterKey, apps: AppService) -> SecretService {
        SecretService { db, master: Arc::new(master), apps }
    }

    async fn key(&self, a: &app::Model) -> ApiResult<Option<DataKey>> {
        match repo::key(&self.db, a.id).await? {
            Some(k) => self.master.unwrap_data_key(a.id, &k.wrapped).map(Some).map_err(ApiError::Internal),
            None => Ok(None),
        }
    }

    async fn vars(&self, a: &app::Model) -> ApiResult<Vec<EnvVar>> {
        let rows = repo::for_app(&self.db, a.id).await?;
        let mut emails: HashMap<i64, Option<String>> = HashMap::new();
        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            let by = match r.updated_by {
                Some(id) => match emails.get(&id) {
                    Some(e) => e.clone(),
                    None => {
                        let e = users::repo::by_id(&self.db, id).await?.map(|u| u.email);
                        emails.insert(id, e.clone());
                        e
                    }
                },
                None => None,
            };
            out.push(EnvVar { name: r.name, updated_at: r.updated_at, updated_by: by });
        }
        Ok(out)
    }

    pub async fn list(&self, me: &AuthUser, name: &str) -> ApiResult<Vec<EnvVar>> {
        let (a, _) = self.apps.access(me, name).await?;
        self.vars(&a).await
    }

    pub async fn change(&self, me: &AuthUser, name: &str, req: EnvChange) -> ApiResult<EnvChanged> {
        if req.set.is_empty() && req.unset.is_empty() {
            return Err(ApiError::BadRequest("nothing to change: give `set` or `unset`".into()));
        }
        for (k, v) in &req.set {
            check_var(k)?;
            if v.len() > MAX_VALUE {
                return Err(ApiError::TooLarge(format!("{k}: values can be at most {} KB", MAX_VALUE >> 10)));
            }
            if v.contains('\0') {
                return Err(ApiError::BadRequest(format!("{k}: env values can't contain a NUL byte")));
            }
        }
        if let Some(k) = req.unset.iter().find(|k| req.set.contains_key(*k)) {
            return Err(ApiError::BadRequest(format!("{k} is both set and unset")));
        }

        let _label = self.apps.lock(&format!("label:{name}")).await;
        let (existing, team, id) = self.apps.resolve(me, name, req.team.as_deref()).await?;
        let label = name;
        let name = id.as_str();
        let _guard = self.apps.lock(name).await;
        let tx = self.db.begin().await?;
        let a = match existing {
            Some(a) => a,
            None => apps::repo::insert(&tx, name, label, team.id).await?, // env before the first deploy
        };
        let key = match repo::key(&tx, a.id).await? {
            Some(k) => self.master.unwrap_data_key(a.id, &k.wrapped).map_err(ApiError::Internal)?,
            None => {
                let (key, wrapped) = self.master.new_data_key(a.id);
                repo::insert_key(&tx, a.id, wrapped).await?;
                key
            }
        };
        for (k, v) in &req.set {
            repo::upsert(&tx, a.id, k, key.seal(k, v), me.id()).await?;
        }
        let mut not_set = Vec::new();
        for k in &req.unset {
            if !repo::delete(&tx, a.id, k).await? {
                not_set.push(k.clone());
            }
        }
        if repo::count(&tx, a.id).await? > MAX_VARS {
            return Err(ApiError::BadRequest(format!("an app can have at most {MAX_VARS} env variables")));
        }
        if req.set.is_empty() && not_set.len() == req.unset.len() {
            // Only unsets of names that weren't set: nothing to restart for.
            tx.commit().await?;
            let vars = self.vars(&a).await?;
            return Ok(EnvChanged { app: name.into(), revision: a.secrets_rev, not_set, restarting: false, vars });
        }
        let revision = repo::bump(&tx, a.clone()).await?;
        let mut detail: Vec<String> = req.set.keys().map(|k| format!("set {k}")).collect();
        detail.extend(req.unset.iter().filter(|k| !not_set.contains(k)).map(|k| format!("unset {k}")));
        let e = Event { user_id: Some(me.id()), team_id: Some(team.id), app: Some(name), action: "env", detail: detail.join(", ") };
        audit::record(&tx, e).await?;
        tx.commit().await?;

        // Committed: now the bucket, sealed values first, then the revision
        // that makes nodes restart the app. If the bucket is down, the
        // values are saved here: the next start of the service seals them
        // ([`SecretService::seal_missing`]), and the next deploy or env
        // change carries the revision.
        let env = self.values(&a).await?;
        let sealed = self.env_key().await?.seal(name, revision as u64, &env);
        let (b, n) = (self.apps.bucket(), name.to_string());
        let restarting = blocking(move || {
            b.put_env(&n, revision as u64, &sealed)?;
            b.set_secrets(&n, revision as u64)
        })
        .await?;
        if restarting {
            self.apps.changes().changed(name);
        }
        let a = apps::repo::by_name(&self.db, name).await?.unwrap_or(a);
        Ok(EnvChanged { app: name.into(), revision, not_set, restarting, vars: self.vars(&a).await? })
    }

    /// The app's env values, decrypted.
    async fn values(&self, a: &app::Model) -> ApiResult<BTreeMap<String, String>> {
        let mut env = BTreeMap::new();
        if let Some(key) = self.key(a).await? {
            for r in repo::for_app(&self.db, a.id).await? {
                let v = key.open(&r.name, &r.sealed).map_err(|e| ApiError::Internal(format!("{} {}: {e}", a.name, r.name)))?;
                env.insert(r.name, v);
            }
        }
        Ok(env)
    }

    /// The app's env values, for a node starting it.
    pub async fn for_node(&self, _node: &AuthNode, name: &str) -> ApiResult<NodeEnv> {
        let a = apps::repo::by_name(&self.db, name)
            .await?
            .ok_or_else(|| ApiError::NotFound(format!("no app named {name} in the deploy service")))?;
        let env = self.values(&a).await?;
        Ok(NodeEnv { app: a.name, revision: a.secrets_rev, env })
    }

    /// The key nodes open sealed secrets in the bucket with.
    pub async fn env_key(&self) -> ApiResult<store::envseal::EnvKey> {
        Ok(self.master.env_key(generation(&self.db).await?))
    }

    /// [`SecretService::seal_missing`] in the background, tried again for a
    /// while if the bucket is down; the service's next start tries too.
    pub fn seal_soon(&self) {
        let me = self.clone();
        tokio::spawn(async move {
            for wait in [5, 30, 120, 600] {
                match me.seal_missing().await {
                    Ok(0) => return,
                    Ok(n) => return tracing::info!("sealed the secrets of {n} app(s) into the bucket"),
                    Err(e) => tracing::warn!("couldn't seal secrets into the bucket ({e}); trying again in {wait}s"),
                }
                tokio::time::sleep(std::time::Duration::from_secs(wait)).await;
            }
        });
    }

    /// Seals into the bucket the secrets of every app that has some and
    /// whose current revision isn't there yet, sealed with the current env
    /// key: secrets set before nodes read them from the bucket or while it
    /// was down, and all of them after a node was removed. Returns how many
    /// apps it sealed.
    pub async fn seal_missing(&self) -> ApiResult<usize> {
        let mut n = 0;
        for a in repo::with_secrets(&self.db).await? {
            // As `change` does, so an older revision never lands on a newer.
            let _guard = self.apps.lock(&a.name).await;
            let Some(a) = apps::repo::by_name(&self.db, &a.name).await? else { continue };
            if a.secrets_rev <= 0 {
                continue;
            }
            let rev = a.secrets_rev as u64;
            let key = self.env_key().await?;
            let (b, name) = (self.apps.bucket(), a.name.clone());
            let have = blocking(move || b.get_env(&name, rev)).await?;
            if have.is_some_and(|sealed| key.open(&a.name, rev, &sealed).is_ok()) {
                continue;
            }
            let sealed = self.env_key().await?.seal(&a.name, rev, &self.values(&a).await?);
            let (b, name) = (self.apps.bucket(), a.name.clone());
            blocking(move || b.put_env(&name, rev, &sealed)).await?;
            n += 1;
        }
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn env_names() {
        for ok in ["DATABASE_URL", "_X", "api_key2"] {
            assert!(super::check_var(ok).is_ok(), "{ok}");
        }
        for bad in ["", "2X", "A-B", "A B", "PATH", "APP_SOCKET"] {
            assert!(super::check_var(bad).is_err(), "{bad}");
        }
    }
}
