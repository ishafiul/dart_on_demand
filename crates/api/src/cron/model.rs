use serde::Serialize;
use utoipa::ToSchema;

/// A `[[cron]]` job in the live version's settings.
#[derive(Serialize, ToSchema)]
pub struct AppCronJob {
    pub name: String,
    /// Five fields, in UTC: `0 3 * * *`.
    pub schedule: String,
    /// Where the app's web server takes it; none if its `CronJobs.on`
    /// handler does.
    pub path: Option<String>,
    /// When it runs next, ms since the epoch: by its schedule, a retry, or a
    /// time the app asked for. In the past while it runs.
    pub next_run: Option<u64>,
    /// Set while a failed run waits to be tried again.
    pub retry: Option<CronRetry>,
    /// None if it hasn't run yet, or only on nodes that didn't keep this.
    pub last_run: Option<CronLastRun>,
}

#[derive(Serialize, ToSchema)]
pub struct CronRetry {
    /// The run's own time, ms since the epoch.
    pub scheduled_at: u64,
    /// Attempts that failed.
    pub tries: u32,
}

/// The last attempt at a run.
#[derive(Serialize, ToSchema)]
pub struct CronLastRun {
    /// The run's own time, ms since the epoch.
    pub scheduled_at: u64,
    /// When this attempt started, ms since the epoch.
    pub started_at: u64,
    /// How long it took, in ms.
    pub took_ms: u64,
    /// 1 for the first.
    pub attempt: u32,
    /// Why it failed; none if it worked.
    pub error: Option<String>,
}
