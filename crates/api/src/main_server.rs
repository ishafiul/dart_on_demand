//! Which deploy service a shared bucket belongs to. Two of them on the same
//! apps would each undo what the other does, so a server that takes over
//! ([`crate::backup::restore`], `api take-over`) writes its id into the
//! bucket, and the one that was there before stops when it sees it.

use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use sea_orm::{ConnectionTrait, DatabaseConnection, DbErr};
use serde::{Deserialize, Serialize};
use store::blob::BlobStore;

use crate::error::{blocking, ApiError, ApiResult};
use crate::{settings, users};

const FILE: &str = "deploy-service.json";
/// This server's id in the bucket, or [`CLAIM`].
const ID: &str = "main_server_id";
/// This server takes the bucket when it starts.
const CLAIM: &str = "claim";
const LOOK_EVERY: Duration = Duration::from_secs(60);
/// The exit code of a server that was replaced: its unit doesn't restart it.
pub const REPLACED: i32 = 78;

#[derive(Serialize, Deserialize)]
struct Record {
    id: String,
    since: DateTime<Utc>,
    #[serde(default)]
    url: String,
}

#[derive(Debug, PartialEq)]
pub enum Place {
    /// The bucket is this server's.
    Main,
    /// This server has no accounts yet, and the bucket is another one's.
    New { other: String },
    /// Another server has the bucket.
    Replaced { by: String },
}

#[derive(Clone)]
pub struct MainServer {
    db: DatabaseConnection,
    store: Arc<dyn BlobStore>,
    url: String,
}

/// From its next start on, this database's server has the bucket.
pub async fn claim<C: ConnectionTrait>(db: &C) -> Result<(), DbErr> {
    settings::set(db, ID, Some(CLAIM)).await
}

impl MainServer {
    pub fn new(db: DatabaseConnection, store: Arc<dyn BlobStore>, url: &str) -> MainServer {
        MainServer { db, store, url: url.to_string() }
    }

    /// Looks whose the bucket is, and takes it if it's nobody's or this
    /// server was told to.
    pub async fn look(&self) -> ApiResult<Place> {
        let mine = settings::get(&self.db, ID).await?;
        let store = self.store.clone();
        let found = blocking(move || store.get(FILE)).await?;
        let found = found.and_then(|b| serde_json::from_slice::<Record>(&b).ok());
        let accounts = users::repo::count(&self.db).await? > 0;
        match (found, mine.as_deref()) {
            (Some(r), Some(id)) if r.id == id => Ok(Place::Main),
            // Nobody's, until this server is in use.
            (None, None) if !accounts => Ok(Place::Main),
            (None, _) | (_, Some(CLAIM)) => self.take().await,
            (Some(r), _) => {
                let other = format!("{} (since {})", r.url, r.since.format("%Y-%m-%d %H:%M UTC"));
                Ok(match accounts {
                    true => Place::Replaced { by: other },
                    false => Place::New { other },
                })
            }
        }
    }

    async fn take(&self) -> ApiResult<Place> {
        let mut b = [0u8; 16];
        getrandom::fill(&mut b).expect("the OS random number generator failed");
        let id: String = b.iter().map(|b| format!("{b:02x}")).collect();
        let record = Record { id: id.clone(), since: Utc::now(), url: self.url.clone() };
        let data = serde_json::to_vec(&record).map_err(|e| ApiError::Internal(e.to_string()))?;
        let store = self.store.clone();
        // The bucket first: if the rest fails, the next start does it again.
        blocking(move || store.put(FILE, &data)).await?;
        settings::set(&self.db, ID, Some(&id)).await?;
        Ok(Place::Main)
    }

    /// Runs until another server has the bucket, and says which. While the
    /// bucket can't be read, nothing is known to have changed.
    pub async fn replaced(&self) -> String {
        loop {
            tokio::time::sleep(LOOK_EVERY).await;
            match self.look().await {
                Ok(Place::Replaced { by }) => return by,
                Ok(_) => {}
                Err(e) => tracing::warn!("can't check whose the bucket is: {e}"),
            }
        }
    }
}

/// What a replaced server says as it stops.
pub fn stopped(by: &str) -> String {
    format!(
        "another deploy service works on this bucket now: {by}. This one stops, so that they don't undo each other's changes.\n\
         If this one should go on instead, and the other is stopped: dod-server take-over (api take-over), then start it again."
    )
}
