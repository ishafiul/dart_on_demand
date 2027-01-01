use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// A `[[cron]]` job in the live version's settings.
#[derive(Serialize, ToSchema)]
pub struct AppCronJob {
    pub name: String,
    /// Five fields: `0 3 * * *`.
    pub schedule: String,
    /// Whose clock that is: `Europe/Berlin`. None: UTC.
    pub timezone: Option<String>,
    /// Where the app's web server takes it; none if its `CronJobs.on`
    /// handler does.
    pub path: Option<String>,
    /// Paused from the console or with `dod`: it runs only when somebody
    /// starts it.
    pub paused: bool,
    /// When it runs next, ms since the epoch: by its schedule, a retry, or a
    /// time the app asked for. In the past while it runs, none while paused.
    pub next_run: Option<u64>,
    /// Set while a failed run waits to be tried again.
    pub retry: Option<CronRetry>,
    /// None if it hasn't run yet, or only on nodes that didn't keep this.
    pub last_run: Option<CronLastRun>,
}

#[derive(Deserialize, ToSchema)]
pub struct ChangeCronJob {
    /// True: no runs by its schedule, or that the app asks for, until it is
    /// false again.
    pub paused: bool,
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
    /// Somebody started it, not the schedule or the app.
    pub manual: bool,
}

impl From<store::cron::LastRun> for CronLastRun {
    fn from(l: store::cron::LastRun) -> CronLastRun {
        CronLastRun { scheduled_at: l.at, started_at: l.started, took_ms: l.took, attempt: l.attempt, error: l.error, manual: l.manual }
    }
}
