use chrono::{Duration, Utc};
use sea_orm::DatabaseConnection;

use super::model::{CreateNode, CreatedNode, NodeDto};
use super::repo;
use crate::audit::{self, Event};
use crate::auth::{token, AuthNode, AuthUser};
use crate::error::{ApiError, ApiResult};

#[derive(Clone)]
pub struct NodeService {
    db: DatabaseConnection,
}

impl NodeService {
    pub fn new(db: DatabaseConnection) -> NodeService {
        NodeService { db }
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
        Ok(repo::all(&self.db).await?.into_iter().map(Into::into).collect())
    }

    /// `by`: the admin doing it; None for the server's `api node add`.
    pub async fn create(&self, by: Option<&AuthUser>, req: CreateNode) -> ApiResult<CreatedNode> {
        if let Some(by) = by {
            by.require_admin()?;
        }
        let name = req.name.trim();
        if !store::valid_name(name) {
            return Err(ApiError::BadRequest(format!("bad node name {name:?}: use letters, digits, - and _ (at most 64)")));
        }
        if repo::by_name(&self.db, name).await?.is_some() {
            return Err(ApiError::Conflict(format!("there's already a node named {name}")));
        }
        let new = token::generate_with(token::NODE_PREFIX);
        let n = repo::insert(&self.db, name, &new.hash).await?;
        let e = Event { user_id: by.map(AuthUser::id), team_id: None, app: None, action: "node.create", detail: name.into() };
        audit::record(&self.db, e).await?;
        Ok(CreatedNode { node: n.into(), token: new.raw })
    }

    pub async fn remove(&self, me: &AuthUser, name: &str) -> ApiResult<()> {
        me.require_admin()?;
        if !repo::delete(&self.db, name).await? {
            return Err(ApiError::NotFound(format!("no node named {name}")));
        }
        let e = Event { user_id: Some(me.id()), team_id: None, app: None, action: "node.remove", detail: name.into() };
        audit::record(&self.db, e).await?;
        Ok(())
    }
}
