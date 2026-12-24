use std::sync::Arc;

use futures_util::{StreamExt, TryStreamExt};
use serde::Deserialize;
use store::bucket::Bucket;
use store::cron::{self, Schedule};
use store::kv::CRON;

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
    path: Option<String>,
}

impl CronService {
    pub fn new(bucket: Arc<Bucket>, kv: KvService) -> CronService {
        CronService { bucket, kv }
    }

    /// The live version's jobs, in its settings' order.
    pub async fn jobs(&self, app: &str) -> ApiResult<Vec<AppCronJob>> {
        let (b, a) = (self.bucket.clone(), app.to_string());
        let current = blocking(move || b.current(&a)).await?;
        let entries = current.and_then(|m| toml::from_str::<SettingsFile>(&m.settings).ok()).unwrap_or_default().cron;
        let now = now_ms();
        futures_util::stream::iter(entries)
            .map(|e| async move {
                let read = self.kv.read_cell(app, &format!("{CRON}.{}", cron::cell_id(&e.name))).await?;
                let value = |key: &[u8]| read.as_ref().and_then(|r| r.view.data.get(key)).map(|(_, v)| v.as_slice());
                let alarm = read.as_ref().and_then(|r| r.view.alarm);
                // A retry counts only while the alarm is set for it.
                let owed = value(cron::OWED).and_then(|v| serde_json::from_slice::<cron::Owed>(v).ok()).filter(|o| Some(o.due) == alarm && o.tried > 0);
                let last = value(cron::LAST).and_then(|v| serde_json::from_slice::<cron::LastRun>(v).ok());
                Ok::<_, ApiError>(AppCronJob {
                    // Not armed yet, a moment after a deploy: by the schedule.
                    next_run: alarm.or_else(|| Schedule::parse(&e.schedule).ok()?.next_after(now)),
                    retry: owed.map(|o| CronRetry { scheduled_at: o.at, tries: o.tried }),
                    last_run: last.map(|l| CronLastRun { scheduled_at: l.at, started_at: l.started, took_ms: l.took, attempt: l.attempt, error: l.error }),
                    name: e.name,
                    schedule: e.schedule,
                    path: e.path,
                })
            })
            .buffered(READS)
            .try_collect()
            .await
    }
}
