use chrono::{Duration, Utc};
use sea_orm::{DatabaseConnection, TransactionTrait};

use std::sync::Arc;

use store::blob::S3Config;

use super::model::{CreateNode, CreatedNode, NodeConfig, NodeDto, ReplaceToken, StorageDto, UpdateNode};
use super::repo;
use crate::audit::{self, Event};
use crate::auth::{token, AuthNode, AuthUser};
use crate::error::{ApiError, ApiResult};
use crate::users;

/// Where apps are stored, for nodes that join and for the console.
#[derive(Clone, Default)]
pub struct Fleet {
    /// `RUNTIME_BUCKET`.
    pub bucket: String,
    /// Its S3 settings, for an `s3://` bucket.
    pub s3: Option<S3Config>,
}

/// The installer a new machine runs to join.
const INSTALLER: &str = "https://raw.githubusercontent.com/ishafiul/dart_on_demand/main/install.sh";

#[derive(Clone)]
pub struct NodeService {
    pub(super) db: DatabaseConnection,
    fleet: Arc<Fleet>,
    /// Where joining nodes call, and where apps are reached.
    site: crate::site::Site,
    /// Counts the changes to how nodes reach each other.
    pub(super) links: Arc<tokio::sync::watch::Sender<u64>>,
}

impl NodeService {
    pub fn new(db: DatabaseConnection, site: crate::site::Site) -> NodeService {
        NodeService { db, fleet: Default::default(), site, links: Arc::new(tokio::sync::watch::Sender::new(0)) }
    }

    pub fn with_fleet(mut self, fleet: Fleet) -> NodeService {
        self.fleet = Arc::new(fleet);
        self
    }

    fn shared(&self) -> bool {
        self.fleet.bucket.starts_with("s3://") && self.fleet.s3.is_some()
    }

    /// Where apps are stored (admins).
    pub fn storage(&self, me: &AuthUser) -> ApiResult<StorageDto> {
        me.require_admin()?;
        Ok(StorageDto {
            bucket: self.fleet.bucket.clone(),
            endpoint: self.fleet.s3.as_ref().map(|s| s.endpoint.clone()),
            shared: self.shared(),
        })
    }

    /// What a joining node needs: the shared bucket and its keys. Refused
    /// while apps are in a folder only this server can read.
    pub fn config(&self) -> ApiResult<NodeConfig> {
        match (&self.fleet.s3, self.shared()) {
            (Some(s3), true) => Ok(NodeConfig {
                bucket: self.fleet.bucket.clone(),
                s3_endpoint: s3.endpoint.clone(),
                s3_region: s3.region.clone(),
                s3_access_key_id: s3.access_key_id.clone(),
                s3_secret_access_key: s3.secret_access_key.clone(),
                apps_url: self.site.app_url().map(|u| u.pattern()),
            }),
            _ => Err(ApiError::Conflict(
                "this server keeps apps in a folder on its own disk, which other machines can't read: \
                 move them to an S3 bucket first (sudo dod-server bucket move)"
                    .into(),
            )),
        }
    }

    /// Pauses or resumes a node (admins). It follows at its next report.
    pub async fn update(&self, me: &AuthUser, name: &str, req: UpdateNode) -> ApiResult<NodeDto> {
        me.require_admin()?;
        let n = repo::by_name(&self.db, name).await?.ok_or_else(|| ApiError::NotFound(format!("no node named {name}")))?;
        if n.main && req.paused == Some(true) {
            return Err(ApiError::Conflict(format!(
                "{name} runs on the deploy service's own machine and can't be paused"
            )));
        }
        if let Some(paused) = req.paused.filter(|p| *p != n.paused) {
            repo::set_paused(&self.db, n.id, paused).await?;
            let action = if paused { "node.pause" } else { "node.resume" };
            audit::record(&self.db, Event { user_id: Some(me.id()), team_id: None, app: None, action, detail: name.into() }).await?;
        }
        let n = repo::by_name(&self.db, name).await?.ok_or_else(|| ApiError::NotFound(format!("no node named {name}")))?;
        Ok(n.into())
    }

    pub async fn authenticate(&self, raw: &str) -> ApiResult<AuthNode> {
        if !raw.starts_with(token::NODE_PREFIX) {
            return Err(ApiError::Unauthorized);
        }
        let n = repo::by_hash(&self.db, &token::hash(raw)).await?.ok_or(ApiError::Unauthorized)?;
        let node = n.clone();
        if n.last_seen_at.is_none_or(|at| Utc::now() - at > Duration::minutes(1)) {
            repo::touch(&self.db, n).await?;
        }
        Ok(AuthNode { node })
    }

    pub async fn list(&self, me: &AuthUser) -> ApiResult<Vec<NodeDto>> {
        me.require_admin()?;
        let users = users::repo::all(&self.db).await?;
        let all = repo::all(&self.db).await?;
        Ok(all
            .iter()
            .map(|n| {
                let left = n.created_by.is_some_and(|by| !users.iter().any(|u| u.id == by && u.admin));
                NodeDto { replace_token: left && !n.main, link_problem: NodeService::link_problem(n, &all), ..n.clone().into() }
            })
            .collect())
    }

    /// `by`: the admin doing it; None for the server's `api node add`.
    pub async fn create(&self, by: Option<&AuthUser>, req: CreateNode) -> ApiResult<CreatedNode> {
        if let Some(by) = by {
            by.require_node_tokens()?;
        }
        let name = req.name.trim();
        if !store::valid_name(name) {
            return Err(ApiError::BadRequest(format!("bad node name {name:?}: use letters, digits, - and _ (at most 64)")));
        }
        if repo::by_name(&self.db, name).await?.is_some() {
            return Err(ApiError::Conflict(format!("there's already a node named {name}")));
        }
        self.check_plain(req.allow_http)?;
        let new = token::generate_with(token::NODE_PREFIX);
        let n = repo::insert(&self.db, name, &new.hash, by.map(AuthUser::id)).await?;
        let e = Event { user_id: by.map(AuthUser::id), team_id: None, app: None, action: "node.create", detail: name.into() };
        audit::record(&self.db, e).await?;
        let join_command = self.join_command(&new.raw);
        Ok(CreatedNode { node: n.into(), token: new.raw, join_command })
    }

    /// A new token for a node (admins), for when someone who isn't an admin
    /// any more saw the old one. That one stops working at once, and the env
    /// key it opened is replaced: the node gets no changes until it joins
    /// again. Follow with [`crate::secrets::SecretService::seal_soon`].
    pub async fn replace_token(&self, me: &AuthUser, name: &str, req: ReplaceToken) -> ApiResult<CreatedNode> {
        me.require_node_tokens()?;
        self.check_plain(req.allow_http)?;
        let missing = || ApiError::NotFound(format!("no node named {name}"));
        let tx = self.db.begin().await?;
        let n = repo::by_name(&tx, name).await?.ok_or_else(missing)?;
        if n.main {
            return Err(ApiError::Conflict(format!("{name} runs on the deploy service's own machine and keeps its token")));
        }
        let new = token::generate_with(token::NODE_PREFIX);
        repo::set_token(&tx, n.id, &new.hash, me.id()).await?;
        // Who saw the old token may have put a key of their own in its place.
        repo::set_link(&tx, n.id, n.kv_node.as_deref(), None, None).await?;
        let e = Event { user_id: Some(me.id()), team_id: None, app: None, action: "node.token", detail: name.into() };
        audit::record(&tx, e).await?;
        crate::secrets::replace_env_key(&tx).await?;
        let n = repo::by_name(&tx, name).await?.ok_or_else(missing)?;
        tx.commit().await?;
        self.links_changed();
        let join_command = self.join_command(&new.raw);
        Ok(CreatedNode { node: n.into(), token: new.raw, join_command })
    }

    fn plain(&self) -> bool {
        !self.site.secure() && !self.site.loopback()
    }

    fn check_plain(&self, allowed: bool) -> ApiResult<()> {
        if self.plain() && !allowed {
            return Err(ApiError::Conflict(format!(
                "this server is at {}, without HTTPS: a machine that joins would get the bucket's keys and app secrets \
                 unencrypted. Set the console's domain first (under Domains), or allow plain HTTP if every machine is \
                 on a private network",
                self.site.public_url()
            )));
        }
        Ok(())
    }

    fn join_command(&self, token: &str) -> String {
        format!(
            "curl -fsSL {INSTALLER} | sudo bash -s -- --join {} --token {}{}",
            self.site.public_url(),
            token,
            if self.plain() { " --allow-http" } else { "" }
        )
    }

    /// Marks the node with this token as the main one: the node on the deploy
    /// service's own machine (`api node main`, run by the installer).
    pub async fn mark_main(&self, raw_token: &str) -> ApiResult<String> {
        let n = self.authenticate(raw_token).await?.node;
        repo::set_main(&self.db, n.id).await?;
        Ok(n.name)
    }

    /// Removes a node: its token stops working, the others cut it off, and the
    /// env key it holds is replaced. Follow with [`crate::secrets::SecretService::seal_soon`].
    pub async fn remove(&self, me: &AuthUser, name: &str) -> ApiResult<()> {
        me.require_admin()?;
        let n = repo::by_name(&self.db, name).await?.ok_or_else(|| ApiError::NotFound(format!("no node named {name}")))?;
        if n.main {
            return Err(ApiError::Conflict(format!(
                "{name} runs on the deploy service's own machine and can't be removed"
            )));
        }
        let tx = self.db.begin().await?;
        if !repo::delete(&tx, name).await? {
            return Err(ApiError::NotFound(format!("no node named {name}")));
        }
        repo::add_removed(&tx, &n).await?;
        let e = Event { user_id: Some(me.id()), team_id: None, app: None, action: "node.remove", detail: name.into() };
        audit::record(&tx, e).await?;
        crate::secrets::replace_env_key(&tx).await?;
        tx.commit().await?;
        self.links_changed();
        Ok(())
    }
}
