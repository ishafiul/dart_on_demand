use std::sync::Arc;

use futures_util::{StreamExt, TryStreamExt};
use serde::Deserialize;
use store::bucket::Bucket;
use store::cron::{self, Schedule};
use store::kv::{self, CRON};

use super::model::{AppCronJob, CronLastRun, CronRetry};
use crate::error::{blocking, ApiError, ApiResult};
use crate::kv::{now_ms, KvService};

/// Jobs read at once.
const READS: usize = 8;

#[derive(Clone)]
pub struct CronService {
    bucket: Arc<Bucket>,
    /// Reads the cells.
    kv: KvService,
}

#[derive(Deserialize, Default)]
struct SettingsFile {
    #[serde(default)]
    cron: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    name: String,
    schedule: String,
    timezone: Option<String>,
    path: Option<String>,
}

impl Entry {
    fn schedule(&self) -> Option<Schedule> {
        let s = Schedule::parse(&self.schedule).ok()?;
        match &self.timezone {
            Some(z) => Some(s.in_zone(cron::zone(z).ok()?)),
            None => Some(s),
        }
    }
}

fn cell(job: &str) -> String {
    format!("{CRON}.{}", cron::cell_id(job))
}

impl CronService {
    pub fn new(bucket: Arc<Bucket>, kv: KvService) -> CronService {
        CronService { bucket, kv }
    }

    async fn declared(&self, app: &str) -> ApiResult<Vec<Entry>> {
        let (b, a) = (self.bucket.clone(), app.to_string());
        let current = blocking(move || b.current(&a)).await?;
        // A preview's never run, so it has none.
        Ok(current.filter(|m| !m.preview).and_then(|m| toml::from_str::<SettingsFile>(&m.settings).ok()).unwrap_or_default().cron)
    }

    /// The node that has `job` now. An error if the live version has no such
    /// job.
    pub(crate) async fn owner(&self, app: &str, job: &str) -> ApiResult<Option<String>> {
        self.known(app, job).await?;
        let (b, a, cell) = (self.bucket.clone(), app.to_string(), cell(job));
        let owner = blocking(move || kv::owner(&*b.store, &a, &cell)).await?;
        Ok(owner.map(|o| o.node).filter(|n| !n.is_empty()))
    }

    async fn known(&self, app: &str, job: &str) -> ApiResult<()> {
        match self.declared(app).await?.iter().any(|e| e.name == job) {
            true => Ok(()),
            false => Err(ApiError::NotFound(format!("the live version has no cron job {job:?}"))),
        }
    }

    /// The last runs of `job`, the newest first.
    pub async fn runs(&self, app: &str, job: &str) -> ApiResult<Vec<CronLastRun>> {
        self.known(app, job).await?;
        let Some(read) = self.kv.read_cell(app, &cell(job)).await? else { return Ok(vec![]) };
        let run = |v: &[u8]| serde_json::from_slice::<cron::LastRun>(v).ok().map(CronLastRun::from);
        let kept = read.view.data.range(cron::RUNS.as_bytes().to_vec()..).take_while(|(k, _)| k.starts_with(cron::RUNS.as_bytes()));
        let mut runs: Vec<_> = kept.filter_map(|(_, (_, v))| run(v)).collect();
        runs.reverse();
        if runs.is_empty() {
            // From a node of a version that kept only this one.
            runs.extend(read.view.data.get(cron::LAST).and_then(|(_, v)| run(v)));
        }
        Ok(runs)
    }

    /// The live version's jobs, in its settings' order.
    pub async fn jobs(&self, app: &str) -> ApiResult<Vec<AppCronJob>> {
        let entries = self.declared(app).await?;
        let now = now_ms();
        futures_util::stream::iter(entries)
            .map(|e| async move {
                let read = self.kv.read_cell(app, &cell(&e.name)).await?;
                let value = |key: &[u8]| read.as_ref().and_then(|r| r.view.data.get(key)).map(|(_, v)| v.as_slice());
                let alarm = read.as_ref().and_then(|r| r.view.alarm);
                // A retry counts only while the alarm is set for it.
                let owed = value(cron::OWED).and_then(|v| serde_json::from_slice::<cron::Owed>(v).ok()).filter(|o| Some(o.due) == alarm && o.tried > 0);
                let last = value(cron::LAST).and_then(|v| serde_json::from_slice::<cron::LastRun>(v).ok());
                let paused = value(cron::PAUSED).is_some();
                Ok::<_, ApiError>(AppCronJob {
                    paused,
                    // Not armed yet, a moment after a deploy: by the schedule.
                    next_run: alarm.or_else(|| e.schedule().filter(|_| !paused)?.next_after(now)),
                    retry: owed.map(|o| CronRetry { scheduled_at: o.at, tries: o.tried }),
                    last_run: last.map(CronLastRun::from),
                    name: e.name,
                    schedule: e.schedule,
                    timezone: e.timezone,
                    path: e.path,
                })
            })
            .buffered(READS)
            .try_collect()
            .await
    }
}
