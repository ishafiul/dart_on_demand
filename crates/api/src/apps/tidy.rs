//! Old versions, and files in the bucket that no version uses: both go once
//! a day (see `cleanup`).
//!
//! A file no version needs may be one that was uploaded for a deploy that
//! comes next, so it's first written down (`unused_files`) and deleted days
//! later. Asking for it, uploading it again or deploying it takes it off the
//! list. Each holds `files` for reading, and a deletion holds it for writing:
//! a build is never deleted between the check that it's there and the deploy.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Utc};
use sea_orm::sea_query::OnConflict;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, Set};

use super::service::AppService;
use crate::entity::{app, asset_bundle, build, lib_bundle, unused_file};
use crate::error::{blocking, ApiResult};

/// How long a file stays after nothing uses it any more.
const WAIT: chrono::Duration = chrono::Duration::days(7);

/// How long nodes that were off can still learn that an app was deleted.
const FORGET: chrono::Duration = chrono::Duration::days(30);

/// What [`AppService::tidy`] deleted.
#[derive(Debug, Default, PartialEq)]
pub struct Tidied {
    pub versions: usize,
    pub files: usize,
}

impl AppService {
    /// Deletes each app's versions beyond its newest `keep` (None: keeps
    /// all; the live one always stays), then files that nothing has used for
    /// [`WAIT`].
    pub async fn tidy(&self, now: DateTime<Utc>, keep: Option<usize>) -> ApiResult<Tidied> {
        let mut done = Tidied::default();
        if let Some(keep) = keep {
            for app in app::Entity::find().all(&self.db).await? {
                let _guard = self.lock(&app.name).await;
                let b = self.bucket.clone();
                done.versions += blocking(move || {
                    let mut n = 0;
                    for old in b.versions(&app.name)?.iter().skip(keep) {
                        n += usize::from(b.delete_version(&app.name, &old.version)?);
                    }
                    Ok(n)
                })
                .await?;
            }
        }
        let names = app::Entity::find().all(&self.db).await?.into_iter().map(|a| a.name).collect();
        let (b, before) = (self.bucket.clone(), (now - FORGET).timestamp().max(0) as u64);
        blocking(move || b.forget_deleted(&names, before)).await?;
        done.files = self.delete_unused(now).await?;
        Ok(done)
    }

    async fn delete_unused(&self, now: DateTime<Utc>) -> ApiResult<usize> {
        let b = self.bucket.clone();
        // The files first: one that a deploy starts to use now counts as used.
        let (files, used) = blocking(move || Ok((b.files()?, b.used_files()?))).await?;
        let unused: HashSet<String> = files.into_iter().filter(|f| !used.contains(f)).collect();
        let known = unused_file::Entity::find().all(&self.db).await?;
        let known: HashMap<String, DateTime<Utc>> = known.into_iter().map(|f| (f.key, f.since)).collect();
        for key in known.keys().filter(|k| !unused.contains(*k)) {
            self.in_use(key).await?;
        }
        let mut n = 0;
        for key in unused {
            match known.get(&key) {
                Some(since) if *since <= now - WAIT => n += usize::from(self.delete_file(&key, now - WAIT).await?),
                Some(_) => {}
                None => {
                    let row = unused_file::ActiveModel { key: Set(key), since: Set(now) };
                    let once = OnConflict::column(unused_file::Column::Key).do_nothing().to_owned();
                    unused_file::Entity::insert(row).on_conflict(once).exec_without_returning(&self.db).await?;
                }
            }
        }
        Ok(n)
    }

    /// Deletes a file, if it still is on the list since before `before`.
    async fn delete_file(&self, key: &str, before: DateTime<Utc>) -> ApiResult<bool> {
        let _files = self.files.write().await;
        if !unused_file::Entity::find_by_id(key).one(&self.db).await?.is_some_and(|f| f.since <= before) {
            return Ok(false);
        }
        // The teams' uploads first: without them, the next deploy uploads it
        // again. The list's row last, so one that failed is tried again.
        let sha = key.split(['/', '.']).nth(1).unwrap_or_default();
        match key.split('/').next() {
            Some("builds") => build::Entity::delete_many().filter(build::Column::Sha256.eq(sha)).exec(&self.db).await?,
            Some("assets") => asset_bundle::Entity::delete_many().filter(asset_bundle::Column::Sha256.eq(sha)).exec(&self.db).await?,
            _ => lib_bundle::Entity::delete_many().filter(lib_bundle::Column::Sha256.eq(sha)).exec(&self.db).await?,
        };
        let (b, k) = (self.bucket.clone(), key.to_string());
        blocking(move || b.delete_file(&k)).await?;
        self.in_use(key).await?;
        Ok(true)
    }

    /// Takes a file off the list of unused ones. Hold `files` for reading
    /// from before the check that the file is there.
    pub(super) async fn in_use(&self, key: &str) -> ApiResult<()> {
        unused_file::Entity::delete_by_id(key).exec(&self.db).await?;
        Ok(())
    }
}
