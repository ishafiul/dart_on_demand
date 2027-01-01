//! `[[cron]]` jobs: each run happens once for the whole fleet.
//!
//! A job is a reserved cell (`cron.<id>`, the id from its name) whose alarm
//! is its next run. The cell has one owner, so one node runs it; the alarm
//! survives nodes, app sleep and moves as any object's does (see `alarms`).
//! The app never sees the cell: the node decides when, and delivers each run
//! to the app's `CronJobs.on` handler, or to a path on its web server.
//!
//! - **Schedules aren't stored.** They come from the live version's settings,
//!   so a deploy or a rollback changes them. Every node *arms* an app's jobs
//!   when it learns of a version: a call to the owner that sets the alarm to
//!   the next run, and changes nothing when it is right already.
//! - **One run of a job at a time.** The alarm stays due while it runs and
//!   moves on after, so runs that came due meanwhile are skipped, and a node
//!   that dies half way leaves the run to the next owner. A run can so
//!   happen twice, never silently not at all.
//! - **After downtime** the missed run happens once, late, whatever number
//!   were missed.
//! - **A failed run** is tried again after 4 s, then 8 s and so on, up to
//!   [`MAX_ATTEMPTS`] times, but never past the next run. What is owed is in
//!   the cell, so a retry moves with it.
//! - **An app can ask for a run at a time of its own** (`CronJobs.runAt`),
//!   besides the schedule: work it keeps elsewhere, such as rows with a due
//!   time in its database, is due then. One time per job, kept in the cell;
//!   any run that starts after it covers it.
//! - **A person can run or pause a job** from the console or with `dod`. A
//!   run asked for is owed like a retry, so it survives its node. A paused
//!   job has no alarm but for such a run; the cell says that it is paused,
//!   so deploys don't bring it back.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use store::cron::{cell_id, run_key, LastRun, Owed, LAST, OWED, PAUSED, RUNS, RUNS_KEPT};
use store::kv::CRON;
use store::settings::CronJob;
use store::work::{CronEdit, UNKNOWN};

use super::kv::cell::Cell;
use super::kv::log::Op;
use super::kv::{now_ms, MOVED};
use super::objects::{node_error, ObjReq, ObjResp, Objects, Target};
use nodelog::log::{log, Event};

/// Times one run is tried.
pub const MAX_ATTEMPTS: u32 = 6;
/// Wait after the first failure; doubles after each.
const BACKOFF_MS: u64 = 4_000;
/// Where a cell keeps the time the app asked for, in ms.
const ASKED: &[u8] = b"asked";
/// An app may change that time once in this long: each change is a write to
/// the bucket that doesn't count against its limit.
const ASK_EVERY: Duration = Duration::from_secs(1);
/// A run may start this much before its time, in ms: clocks and timers differ.
const EARLY: u64 = 50;

/// Events for a job's cell, as `x-dod-event`.
pub(crate) const RUN: &str = "cron";
pub(crate) const ARM: &str = "cron-arm";
pub(crate) const ASK: &str = "cron-ask";
const EDIT: &str = "cron-edit";

/// Set on the app's answer: don't try this run again.
pub const NO_RETRY: &str = "x-dod-cron-no-retry";

/// Held while a cell's alarm is worked out and saved. When the app last
/// changed the time it asks for.
type Saving = Arc<Mutex<Option<Instant>>>;

/// Each app's jobs, from its live version.
#[derive(Default)]
pub struct Jobs {
    live: RwLock<HashMap<String, Arc<[CronJob]>>>,
    /// By app and cell id, for cells saved here.
    saving: Mutex<HashMap<(String, String), Saving>>,
}

impl Jobs {
    fn of(&self, app: &str) -> Option<Arc<[CronJob]>> {
        self.live.read().unwrap().get(app).cloned()
    }

    fn saving(&self, app: &str, id: &str) -> Saving {
        self.saving.lock().unwrap().entry((app.to_string(), id.to_string())).or_default().clone()
    }
}

fn owed(cell: &Cell) -> Option<Owed> {
    serde_json::from_slice(&cell.get(OWED).ok()??.value).ok()
}

fn asked(cell: &Cell) -> Option<u64> {
    serde_json::from_slice(&cell.get(ASKED).ok()??.value).ok()
}

fn paused(cell: &Cell) -> bool {
    matches!(cell.get(PAUSED), Ok(Some(_)))
}

/// The next run: by the schedule, or sooner if the app asked for it.
fn next(job: &CronJob, asked: Option<u64>, after: u64) -> Option<u64> {
    job.schedule.next_after(after).into_iter().chain(asked).min()
}

enum Outcome {
    Ran,
    Failed { why: String, retry: bool },
    /// This node is stopping or paused: another one runs it.
    LeftOver,
}

/// Held while a job runs here: no second run, and the cell isn't let go.
struct Running {
    objects: Arc<Objects>,
    cell: Arc<Cell>,
    key: (String, String, String),
}

impl Drop for Running {
    fn drop(&mut self) {
        self.cell.unpin();
        self.objects.alarms.finished(&self.key);
    }
}

fn target(id: &str) -> Target {
    Target { binding: CRON.into(), id: id.into(), name: None }
}

fn event(name: &str, body: String) -> ObjReq {
    let trusted = vec![("x-dod-event".to_string(), name.to_string())];
    ObjReq { method: "POST".into(), path: "/".into(), headers: vec![], body: body.into(), trusted }
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    tokio::task::spawn_blocking(f).await.unwrap_or_else(|e| Err(e.to_string()))
}

impl Objects {
    /// `app`'s live version has these jobs: from now on they are due here.
    /// An error means some may not be scheduled: call it again.
    pub async fn set_crons(self: &Arc<Self>, app: &str, jobs: Vec<CronJob>) -> Result<(), String> {
        let ids: Vec<(String, String)> = jobs.iter().map(|j| (j.name.clone(), cell_id(&j.name))).collect();
        // Kept when empty: a run left from before must find that its job is gone.
        self.crons.live.write().unwrap().insert(app.to_string(), jobs.into());
        for (name, id) in ids {
            let r = self.call(app, &target(&id), event(ARM, String::new()), false).await;
            if !(200..300).contains(&r.status) {
                return Err(format!("cron {name}: not scheduled yet: {}", String::from_utf8_lossy(&r.body)));
            }
        }
        Ok(())
    }

    /// `app` was removed.
    pub fn forget_crons(&self, app: &str) {
        self.crons.live.write().unwrap().remove(app);
        self.crons.saving.lock().unwrap().retain(|(a, _), _| a != app);
    }

    /// `app` asks for a run of its job `name` at `at` (ms), or for none.
    pub(crate) async fn ask_cron(self: &Arc<Self>, app: &str, name: &str, at: Option<u64>) -> ObjResp {
        if !self.crons.of(app).is_some_and(|jobs| jobs.iter().any(|j| j.name == name)) {
            return node_error(404, format!("no [[cron]] job {name:?} in the app's settings"));
        }
        let body = serde_json::json!(at).to_string();
        self.call(app, &target(&cell_id(name)), event(ASK, body), false).await
    }

    /// Runs, pauses or resumes a job from outside the app.
    pub(crate) async fn change_cron(self: &Arc<Self>, app: &str, name: &str, edit: CronEdit) -> ObjResp {
        let r = self.call(app, &target(&cell_id(name)), event(EDIT, serde_json::json!(edit).to_string()), false).await;
        match r.status {
            // An older node took it for its alarm.
            202 | 204 => node_error(UNKNOWN, "the node that has this job doesn't know how to do that: update it"),
            _ => r,
        }
    }

    /// A job's alarm is due, as far as this node knows: asks the owner to
    /// run it (maybe this node).
    pub(crate) async fn fire_cron(self: &Arc<Self>, app: &str, id: &str) {
        // Not an app this node has, or it starts none now: other nodes list
        // the wake entry too, and so does this one again in a minute.
        if self.crons.of(app).is_none() || !self.ready() {
            return;
        }
        let r = self.call(app, &target(id), event(RUN, String::new()), false).await;
        if !(200..300).contains(&r.status) {
            log(Event::Warn, app, format!("cron: a run is due but not started yet: {} {}", r.status, String::from_utf8_lossy(&r.body)));
            self.alarms.retry(app, CRON, id, now_ms() + 30_000);
        }
    }

    /// On the owner. Answers at once: a run goes on after it.
    pub(crate) async fn cron_here(self: &Arc<Self>, app: &str, t: &Target, event: &str, body: &[u8]) -> ObjResp {
        if !self.ready() {
            // Paused: let a node that starts apps have it.
            let (kv, a, c) = (self.kv.clone(), app.to_string(), t.cell());
            let _ = tokio::task::spawn_blocking(move || kv.let_go(&a, &c)).await;
            return node_error(MOVED, "this node starts no apps now");
        }
        let jobs = self.crons.of(app);
        if event == EDIT {
            let job = jobs.and_then(|jobs| jobs.iter().find(|j| cell_id(&j.name) == t.id).cloned());
            let Some(job) = job else { return node_error(503, "the node hasn't scheduled this job yet; try again in a few seconds") };
            let Ok(edit) = serde_json::from_slice(body) else { return node_error(UNKNOWN, "unknown change") };
            return self.edit_cron(app, t, job, edit).await;
        }
        let Some(jobs) = jobs else { return ObjResp::empty(204) };
        let Some(cell) = self.kv.open_cell(app, &t.cell()) else { return node_error(503, "the job moved; try again") };
        let job = jobs.iter().find(|j| cell_id(&j.name) == t.id).cloned();
        if event == ARM {
            let Some(job) = job else { return ObjResp::empty(204) };
            let (me, a, id) = (self.clone(), app.to_string(), t.id.clone());
            return match blocking(move || me.arm(&a, &id, &cell, &job)).await {
                Ok(()) => ObjResp::empty(204),
                Err(e) => node_error(503, e),
            };
        }
        if event == ASK {
            let Some(job) = job else { return ObjResp::empty(204) };
            let Ok(at) = serde_json::from_slice::<Option<u64>>(body) else { return node_error(400, "want a time in ms, or null") };
            let (me, a, id) = (self.clone(), app.to_string(), t.id.clone());
            return match blocking(move || me.ask(&a, &id, &cell, &job, at)).await {
                Ok(true) => ObjResp::empty(204),
                Ok(false) => node_error(429, "asked for another time less than a second ago; try again"),
                Err(e) => node_error(503, e),
            };
        }
        let due = match cell.alarm() {
            Some(at) if at <= now_ms() + EARLY => at,
            Some(later) => {
                self.alarms.add(app, CRON, &t.id, later);
                return ObjResp::empty(204);
            }
            None => return ObjResp::empty(204),
        };
        let Some(running) = self.claim(app, &t.id, cell) else { return ObjResp::empty(204) };
        let (me, app, id) = (self.clone(), app.to_string(), t.id.clone());
        tokio::spawn(async move { me.run_cron(&app, &id, job, due, running).await });
        ObjResp::empty(202)
    }

    /// None if the job runs already.
    fn claim(self: &Arc<Self>, app: &str, id: &str, cell: Arc<Cell>) -> Option<Running> {
        let key = (app.to_string(), CRON.to_string(), id.to_string());
        if !self.alarms.started(&key) {
            return None;
        }
        cell.pin();
        Some(Running { objects: self.clone(), cell, key })
    }

    async fn edit_cron(self: &Arc<Self>, app: &str, t: &Target, job: CronJob, edit: CronEdit) -> ObjResp {
        let Some(cell) = self.kv.open_cell(app, &t.cell()) else { return node_error(503, "the job moved; try again") };
        let done = || ObjResp { status: 200, headers: vec![], body: "{}".into() };
        let (me, a, id) = (self.clone(), app.to_string(), t.id.clone());
        if edit != CronEdit::Run {
            return match blocking(move || me.pause(&a, &id, &cell, &job, edit == CronEdit::Pause)).await {
                Ok(()) => done(),
                Err(e) => node_error(503, e),
            };
        }
        let Some(running) = self.claim(app, &t.id, cell.clone()) else { return node_error(409, "it is running right now") };
        let due = match blocking(move || me.owe_now(&a, &id, &cell)).await {
            Ok(due) => due,
            Err(e) => return node_error(503, e),
        };
        let (me, app, id) = (self.clone(), app.to_string(), t.id.clone());
        tokio::spawn(async move { me.run_cron(&app, &id, Some(job), due, running).await });
        done()
    }

    /// Saves that a run is due now, and since when. One that is late, or
    /// waits to be tried again, is the one to run.
    fn owe_now(&self, app: &str, id: &str, cell: &Cell) -> Result<u64, String> {
        let saving = self.crons.saving(app, id);
        let _held = saving.lock().unwrap();
        let (now, before) = (now_ms(), cell.alarm());
        let run = match owed(cell).filter(|o| before == Some(o.due)) {
            Some(waits) => Owed { due: now, ..waits },
            None => Owed { at: before.filter(|at| *at <= now).unwrap_or(now), due: now, tried: 0, manual: true },
        };
        let put = Op::Put(OWED.to_vec(), 0, serde_json::to_vec(&run).unwrap_or_default());
        cell.write_all(vec![put, Op::Alarm(now)]).map_err(|e| e.msg)?;
        self.alarm_moved(app, &target(id), before, now)?;
        Ok(now)
    }

    /// Pauses the job, or schedules it again. A run that goes on is left to
    /// end; one that waits to be tried again is dropped.
    fn pause(&self, app: &str, id: &str, cell: &Cell, job: &CronJob, pause: bool) -> Result<(), String> {
        let saving = self.crons.saving(app, id);
        let _held = saving.lock().unwrap();
        if pause {
            let before = cell.alarm();
            let ops = vec![Op::Put(PAUSED.to_vec(), 0, b"1".to_vec()), Op::Delete(OWED.to_vec()), Op::Alarm(0)];
            cell.write_all(ops).map_err(|e| e.msg)?;
            return self.alarm_moved(app, &target(id), before, 0);
        }
        cell.write_all(vec![Op::Delete(PAUSED.to_vec())]).map_err(|e| e.msg)?;
        self.arm_held(app, id, cell, job)
    }

    /// Sets the job's alarm to its next run. One that is due already, or a
    /// retry, stays: it is late, not wrong.
    fn arm(&self, app: &str, id: &str, cell: &Cell, job: &CronJob) -> Result<(), String> {
        let saving = self.crons.saving(app, id);
        let _held = saving.lock().unwrap();
        self.arm_held(app, id, cell, job)
    }

    /// Keeps the time the app asked for, and moves the alarm to it if it is
    /// next. While a run is due or going on, that is left to its end. False:
    /// too soon after the last change.
    fn ask(&self, app: &str, id: &str, cell: &Cell, job: &CronJob, at: Option<u64>) -> Result<bool, String> {
        let saving = self.crons.saving(app, id);
        let mut last = saving.lock().unwrap();
        // By this node's clock, so a run that starts from now on covers it.
        let at = at.map(|at| at.max(now_ms()));
        if at == asked(cell) {
            return Ok(true);
        }
        if last.is_some_and(|l| l.elapsed() < ASK_EVERY) {
            return Ok(false);
        }
        *last = Some(Instant::now());
        let mut ops = vec![match at {
            Some(at) => Op::Put(ASKED.to_vec(), 0, at.to_string().into_bytes()),
            None => Op::Delete(ASKED.to_vec()),
        }];
        // The time it had is due and its run may not have started: that run
        // is owed, or its alarm would match nothing and be passed over.
        if let Some(old) = asked(cell).filter(|old| *old <= now_ms() + EARLY && cell.alarm() == Some(*old)) {
            let run = Owed { at: old, due: old, tried: 0, manual: false };
            ops.push(Op::Put(OWED.to_vec(), 0, serde_json::to_vec(&run).unwrap_or_default()));
        }
        cell.write_all(ops).map_err(|e| e.msg)?;
        self.arm_held(app, id, cell, job)?;
        Ok(true)
    }

    fn arm_held(&self, app: &str, id: &str, cell: &Cell, job: &CronJob) -> Result<(), String> {
        if paused(cell) {
            return Ok(());
        }
        let now = now_ms();
        let before = cell.alarm();
        let keep = before.filter(|at| *at <= now || owed(cell).is_some_and(|o| o.due == *at));
        let at = match keep.or_else(|| next(job, asked(cell), now)) {
            Some(at) => at,
            None => return Ok(()),
        };
        if before != Some(at) {
            cell.write_all(vec![Op::Alarm(at)]).map_err(|e| e.msg)?;
        }
        self.alarm_moved(app, &target(id), before, at)
    }

    async fn run_cron(self: Arc<Self>, app: &str, id: &str, job: Option<CronJob>, due: u64, running: Running) {
        let cell = running.cell.clone();
        // In this order: `ask` replaces the time and marks it owed in one write.
        let wanted = asked(&cell) == Some(due);
        let owed = owed(&cell).filter(|o| o.due == due);
        let (at, tried, manual) = owed.as_ref().map_or((due, 0, false), |o| (o.at, o.tried, o.manual));
        let (mut retry, mut last) = (None, None);
        let started = now_ms();
        // A version since may have dropped the job, or moved its times.
        if let Some(job) = job.as_ref().filter(|j| owed.is_some() || !paused(&cell) && (j.schedule.matches(due) || wanted)) {
            let label = format!("cron {}", job.name);
            let outcome = self.deliver_cron(app, job, at, tried).await;
            let error = match &outcome {
                Outcome::Failed { why, .. } => Some(why.clone()),
                _ => None,
            };
            last = Some(LastRun { at, started, took: now_ms().saturating_sub(started), attempt: tried + 1, error, manual });
            match outcome {
                Outcome::Ran => {
                    let late = started.saturating_sub(at) / 1000;
                    let late = if tried == 0 && late >= 5 { format!(", {late}s late") } else { String::new() };
                    log(Event::Info, app, format!("{label}: ran in {:.1}s{late}", (now_ms() - started) as f64 / 1000.0));
                }
                Outcome::LeftOver => {
                    log(Event::Info, app, format!("{label}: left for another node, this one is stopping or paused"));
                    let (kv, a, c) = (self.kv.clone(), app.to_string(), target(id).cell());
                    drop(running);
                    let _ = tokio::task::spawn_blocking(move || kv.let_go(&a, &c)).await;
                    return;
                }
                Outcome::Failed { why, retry: again } => {
                    let wait = BACKOFF_MS << tried.min(16);
                    let next = next(job, asked(&cell).filter(|a| *a > started), now_ms().max(due));
                    let at_retry = now_ms() + wait;
                    let then = if !again {
                        "not tried again".to_string()
                    } else if paused(&cell) {
                        "not tried again, the job is paused".to_string()
                    } else if tried + 1 >= MAX_ATTEMPTS {
                        format!("failed {MAX_ATTEMPTS} times, given up")
                    } else if next.is_some_and(|n| n <= at_retry) {
                        "its next run comes first".to_string()
                    } else {
                        retry = Some(Owed { at, due: at_retry, tried: tried + 1, manual });
                        format!("trying again in {}s", wait / 1000)
                    };
                    log(Event::Warn, app, format!("{label}: failed: {why}; {then}"));
                }
            }
        }
        let (me, a, i) = (self.clone(), app.to_string(), id.to_string());
        let saved = blocking(move || {
            let saving = me.crons.saving(&a, &i);
            let _held = saving.lock().unwrap();
            // Asked for while it ran: still to come. Before: this was it.
            let (old, ask) = (asked(&cell), asked(&cell).filter(|a| *a > started));
            // `due` too: this clock may be a moment behind the one it was set by.
            let (off, before) = (paused(&cell), cell.alarm().unwrap_or(due));
            let next = job.filter(|_| !off).and_then(|j| next(&j, ask, now_ms().max(due)));
            // Paused while it ran.
            let retry = retry.filter(|_| !off);
            let alarm = retry.as_ref().map(|r| r.due).or(next).unwrap_or(0);
            let mut ops = vec![Op::Alarm(alarm)];
            match retry {
                Some(r) => ops.push(Op::Put(OWED.to_vec(), 0, serde_json::to_vec(&r).unwrap_or_default())),
                None if owed.is_some() => ops.push(Op::Delete(OWED.to_vec())),
                None => {}
            }
            if ask != old {
                ops.push(Op::Delete(ASKED.to_vec()));
            }
            if let Some(l) = last {
                let run = serde_json::to_vec(&l).unwrap_or_default();
                ops.push(Op::Put(LAST.to_vec(), 0, run.clone()));
                ops.push(Op::Put(run_key(l.started).into_bytes(), 0, run));
                let mut old = Vec::new();
                cell.scan(RUNS.as_bytes(), |k, _| {
                    old.push(k.to_vec());
                    true
                })
                .map_err(|e| e.msg)?;
                old.truncate((old.len() + 1).saturating_sub(RUNS_KEPT));
                ops.extend(old.into_iter().map(Op::Delete));
            }
            cell.write_all(ops).map_err(|e| e.msg)?;
            me.alarm_moved(&a, &target(&i), Some(before), alarm)
        })
        .await;
        drop(running);
        if let Err(e) = saved {
            log(Event::Warn, app, format!("cron: the next run wasn't saved, so this one may happen again: {e}"));
            self.alarms.retry(app, CRON, id, now_ms() + 30_000);
        }
    }

    async fn deliver_cron(&self, app: &str, job: &CronJob, at: u64, tried: u32) -> Outcome {
        let failed = |why: String, retry| if self.ready() { Outcome::Failed { why, retry } } else { Outcome::LeftOver };
        let Some(d) = self.deliverer() else { return Outcome::LeftOver };
        let body = serde_json::json!({ "name": job.name, "schedule": job.schedule.text(), "scheduledTime": at, "attempt": tried + 1 });
        let req = ObjReq {
            method: "POST".into(),
            path: job.path.clone().unwrap_or_else(|| "/".into()),
            headers: vec![
                ("content-type".into(), "application/json".into()),
                ("x-dod-event".into(), RUN.into()),
                ("x-dod-cron".into(), job.name.clone()),
                ("x-dod-cron-schedule".into(), job.schedule.text().into()),
                ("x-dod-cron-time".into(), at.to_string()),
                ("x-dod-cron-attempt".into(), (tried + 1).to_string()),
            ],
            body: body.to_string().into(),
            trusted: vec![],
        };
        let run = if job.path.is_some() { d.web(app.to_string(), req) } else { d.deliver(app.to_string(), req) };
        match tokio::time::timeout(job.timeout, run).await {
            // Not again: the app may still be at it.
            Err(_) => failed(format!("still running after its timeout of {}s", Duration::as_secs(&job.timeout)), false),
            Ok(Err(e)) => failed(e, true),
            Ok(Ok(r)) if (200..300).contains(&r.status) => Outcome::Ran,
            Ok(Ok(r)) => {
                let text = String::from_utf8_lossy(&r.body);
                let why: String = crate::error_in(&r.body).unwrap_or_else(|| text.into_owned()).chars().take(300).collect();
                failed(format!("{} {}", r.status, why.trim()).trim_end().to_string(), r.header(NO_RETRY).is_none())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
    use std::sync::Mutex;

    use store::blob::{BlobStore, FsStore};
    use store::settings::{parse_settings, Limits};

    use super::super::alarms::{wake_key, PREFIX};
    use super::super::kv::{Durability, Kv, KvConfig};
    use super::super::objects::{Deliver, Delivered};
    use super::*;

    /// A fake app: answers `status`, notes each run's time and attempt.
    struct App {
        status: AtomicU16,
        ready: AtomicBool,
        runs: Mutex<Vec<(u64, u32)>>,
        slow: Duration,
    }

    impl App {
        fn new(slow: u64) -> Arc<App> {
            Arc::new(App { status: AtomicU16::new(200), ready: AtomicBool::new(true), runs: Mutex::default(), slow: Duration::from_millis(slow) })
        }

        fn runs(&self) -> Vec<(u64, u32)> {
            self.runs.lock().unwrap().clone()
        }
    }

    struct To(Arc<App>);

    impl Deliver for To {
        fn deliver(&self, _app: String, req: ObjReq) -> Delivered {
            let n = |k: &str| req.headers.iter().find(|(h, _)| h == k).unwrap().1.parse::<u64>().unwrap();
            self.0.runs.lock().unwrap().push((n("x-dod-cron-time"), n("x-dod-cron-attempt") as u32));
            let app = self.0.clone();
            Box::pin(async move {
                tokio::time::sleep(app.slow).await;
                Ok(ObjResp::empty(app.status.load(Ordering::SeqCst)))
            })
        }

        fn ready(&self) -> bool {
            self.0.ready.load(Ordering::SeqCst)
        }
    }

    struct Bed {
        dir: std::path::PathBuf,
        store: Arc<dyn BlobStore>,
    }

    impl Bed {
        fn new(tag: &str) -> Bed {
            let dir = std::env::temp_dir().join(format!("cron-test-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let store = Arc::new(FsStore::open(&dir.join("bucket")).unwrap());
            Bed { dir, store }
        }

        /// A node that other nodes reach.
        async fn node(&self, id: &'static str, app: &Arc<App>) -> Arc<Objects> {
            let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let cfg = KvConfig {
                dir: self.dir.join(id),
                node: id.into(),
                addr: Some(format!("http://{}", l.local_addr().unwrap())),
                link: crate::link::Link::by_hand(Some("t".into())),
                durability: Durability::Bucket,
                release_after: Duration::from_secs(3600),
                write_limit: Some(2),
                store_limit: None,
                app_limit: None,
            };
            let store = self.store.clone();
            let kv = tokio::task::spawn_blocking(move || Kv::open(cfg, store)).await.unwrap().unwrap();
            let o = Arc::new(Objects::new(kv.clone()));
            o.set_deliver(Arc::new(To(app.clone())));
            tokio::spawn(super::super::kv::peer::serve(l, kv, Some(o.clone()), "t".into()));
            o
        }

        fn wakes(&self) -> usize {
            self.store.children(PREFIX).unwrap().len()
        }
    }

    impl Drop for Bed {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn jobs(schedule: &str) -> Vec<CronJob> {
        parse_settings(&format!("[[cron]]\nname = \"job\"\nschedule = \"{schedule}\"\n"), &Limits::default()).unwrap().cron
    }

    fn id() -> String {
        cell_id("job")
    }

    fn cell(o: &Objects) -> Arc<Cell> {
        o.kv.open_cell("shop", &target(&id()).cell()).unwrap()
    }

    /// Makes the job due at `at`, as if that time had come.
    async fn due(o: &Arc<Objects>, at: u64) {
        let (o, c) = (o.clone(), cell(o));
        blocking(move || {
            let before = c.alarm();
            c.write_all(vec![Op::Alarm(at)]).map_err(|e| e.msg)?;
            o.alarm_moved("shop", &target(&id()), before, at)
        })
        .await
        .unwrap();
    }

    async fn idle(o: &Objects) {
        for _ in 0..500 {
            if o.alarms.started(&("shop".into(), CRON.into(), id())) {
                o.alarms.finished(&("shop".into(), CRON.into(), id()));
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("still running");
    }

    const MIN: u64 = 60_000;

    fn this_minute() -> u64 {
        now_ms() / MIN * MIN
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn one_run_for_every_node() {
        let (bed, app) = (Bed::new("fleet"), App::new(200));
        let (a, b) = (bed.node("a", &app).await, bed.node("b", &app).await);
        a.set_crons("shop", jobs("* * * * *")).await.unwrap();
        b.set_crons("shop", jobs("* * * * *")).await.unwrap();
        assert_eq!(bed.wakes(), 1, "both nodes armed the same alarm");
        assert!(cell(&a).alarm().unwrap() > now_ms());

        let at = this_minute() - 3 * MIN;
        due(&a, at).await;
        let i = id();
        // Both nodes' timers go off, more than once.
        tokio::join!(a.fire_cron("shop", &i), b.fire_cron("shop", &i), b.fire_cron("shop", &i));
        // A deploy while it runs doesn't skip or repeat it.
        b.set_crons("shop", jobs("* * * * *")).await.unwrap();
        idle(&a).await;
        b.fire_cron("shop", &i).await;
        assert_eq!(app.runs(), [(at, 1)], "three were missed: one late run");
        assert!(cell(&a).alarm().unwrap() > now_ms());
        assert_eq!(bed.wakes(), 1);
        assert_eq!(a.kv.known_writes("shop", &super::super::kv::month(now_ms()), true), 0, "not the app's writes");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn retries_until_it_works_or_gives_up() {
        let (bed, app) = (Bed::new("retry"), App::new(0));
        let a = bed.node("a", &app).await;
        // Yearly, so the next run is never sooner than a retry. (Its own
        // minute is matched by asking for the run it last had.)
        let yearly = jobs("0 0 1 1 *");
        a.set_crons("shop", yearly.clone()).await.unwrap();
        let next = cell(&a).alarm().unwrap();
        let mut at = 0;
        while yearly[0].schedule.next_after(at).unwrap() < now_ms() {
            at = yearly[0].schedule.next_after(at).unwrap();
        }
        app.status.store(500, Ordering::SeqCst);
        due(&a, at).await;
        for n in 1..=MAX_ATTEMPTS {
            a.fire_cron("shop", &id()).await;
            idle(&a).await;
            assert_eq!(app.runs().last(), Some(&(at, n)));
            if n == MAX_ATTEMPTS {
                break;
            }
            // Owed in the cell, and a deploy leaves it alone.
            let o = owed(&cell(&a)).unwrap();
            assert_eq!((o.at, o.tried, Some(o.due)), (at, n, cell(&a).alarm()));
            a.set_crons("shop", yearly.clone()).await.unwrap();
            assert_eq!(cell(&a).alarm(), Some(o.due));
            // Bring the retry forward.
            let (c, soon) = (cell(&a), Owed { due: now_ms() - 1, ..o });
            let put = Op::Put(OWED.to_vec(), 0, serde_json::to_vec(&soon).unwrap());
            blocking(move || c.write_all(vec![put]).map_err(|e| e.msg)).await.unwrap();
            due(&a, soon.due).await;
        }
        assert_eq!(app.runs().len(), MAX_ATTEMPTS as usize);
        assert!(owed(&cell(&a)).is_none());
        assert_eq!(cell(&a).alarm(), Some(next), "given up: back to the schedule");
        let last = || serde_json::from_slice::<LastRun>(&cell(&a).get(LAST).unwrap().unwrap().value).unwrap();
        assert_eq!((last().at, last().attempt, last().error.as_deref()), (at, MAX_ATTEMPTS, Some("500")));

        // A new run starts counting again.
        app.status.store(200, Ordering::SeqCst);
        due(&a, at).await;
        a.fire_cron("shop", &id()).await;
        idle(&a).await;
        assert_eq!(app.runs().last(), Some(&(at, 1)));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn follows_the_deployed_schedule() {
        let (bed, app) = (Bed::new("deploys"), App::new(0));
        let a = bed.node("a", &app).await;
        // Half a year away, so today is never between the two.
        let month: u32 = super::super::kv::month(now_ms())[5..].parse().unwrap();
        let on = |day: u32| jobs(&format!("0 0 {day} {} *", (month + 5) % 12 + 1));
        a.set_crons("shop", on(1)).await.unwrap();
        let before = cell(&a).alarm().unwrap();
        a.set_crons("shop", on(2)).await.unwrap();
        assert_eq!(cell(&a).alarm(), Some(before + 24 * 60 * MIN));
        assert_eq!(bed.wakes(), 1, "the old wake entry is gone");

        // Due by a schedule it no longer has: nothing runs.
        due(&a, this_minute() - MIN).await;
        a.fire_cron("shop", &id()).await;
        idle(&a).await;
        assert_eq!(cell(&a).alarm(), Some(before + 24 * 60 * MIN));
        // The job is gone from the settings: its alarm goes when it's due.
        a.set_crons("shop", vec![]).await.unwrap();
        due(&a, this_minute() - MIN).await;
        a.fire_cron("shop", &id()).await;
        idle(&a).await;
        assert_eq!((app.runs().len(), cell(&a).alarm(), bed.wakes()), (0, None, 0));
        // An app this node doesn't know is left to those that do.
        a.fire_cron("other", &id()).await;
        assert!(a.kv.open_cell("other", &target(&id()).cell()).is_none());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn runs_when_the_app_asks() {
        let (bed, app) = (Bed::new("asks"), App::new(300));
        let (a, b) = (bed.node("a", &app).await, bed.node("b", &app).await);
        let yearly = jobs("0 0 1 1 *");
        a.set_crons("shop", yearly.clone()).await.unwrap();
        b.set_crons("shop", yearly.clone()).await.unwrap();
        let scheduled = cell(&a).alarm().unwrap();
        assert_eq!(b.ask_cron("shop", "nope", Some(1)).await.status, 404);

        // From another node; a deploy keeps it; asking again changes nothing.
        let at = now_ms() + 3000;
        assert_eq!(b.ask_cron("shop", "job", Some(at)).await.status, 204);
        assert_eq!(b.ask_cron("shop", "job", Some(at)).await.status, 204);
        assert_eq!(b.ask_cron("shop", "job", Some(at + 1)).await.status, 429, "a second change at once");
        b.set_crons("shop", yearly.clone()).await.unwrap();
        assert_eq!((cell(&a).alarm(), bed.wakes()), (Some(at), 1));

        // Not needed after all.
        tokio::time::sleep(ASK_EVERY).await;
        assert_eq!(a.ask_cron("shop", "job", None).await.status, 204);
        assert_eq!((cell(&a).alarm(), bed.wakes()), (Some(scheduled), 1));

        // In the past: now. Asked for again while it runs: once more after.
        tokio::time::sleep(ASK_EVERY).await;
        a.ask_cron("shop", "job", Some(5)).await;
        a.fire_cron("shop", &id()).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(app.runs().len(), 1);
        a.crons.saving("shop", &id()).lock().unwrap().take();
        assert_eq!(a.ask_cron("shop", "job", Some(6)).await.status, 204);
        idle(&a).await;
        a.fire_cron("shop", &id()).await;
        idle(&a).await;
        a.fire_cron("shop", &id()).await;
        idle(&a).await;
        assert_eq!(app.runs().len(), 2);
        assert_eq!((cell(&a).alarm(), asked(&cell(&a)), bed.wakes()), (Some(scheduled), None, 1));

        // Replaced just as it comes due, before its run starts: both run.
        tokio::time::sleep(ASK_EVERY).await;
        a.ask_cron("shop", "job", Some(7)).await;
        tokio::time::sleep(ASK_EVERY).await;
        let later = now_ms() + 60_000;
        assert_eq!(a.ask_cron("shop", "job", Some(later)).await.status, 204);
        a.fire_cron("shop", &id()).await;
        idle(&a).await;
        assert_eq!((app.runs().len(), cell(&a).alarm(), owed(&cell(&a)).is_none()), (3, Some(later), true));
    }

    async fn change(o: &Arc<Objects>, edit: CronEdit) -> u16 {
        o.change_cron("shop", "job", edit).await.status
    }

    fn past(o: &Objects) -> Vec<LastRun> {
        let mut runs = Vec::new();
        cell(o).scan(RUNS.as_bytes(), |_, v| {
            runs.push(serde_json::from_slice(v).unwrap());
            true
        })
        .unwrap();
        runs
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_person_runs_a_job() {
        let (bed, app) = (Bed::new("person"), App::new(200));
        let (a, b) = (bed.node("a", &app).await, bed.node("b", &app).await);
        assert_eq!(change(&a, CronEdit::Run).await, 503, "no such job yet");
        let yearly = jobs("0 0 1 1 *");
        a.set_crons("shop", yearly.clone()).await.unwrap();
        b.set_crons("shop", yearly.clone()).await.unwrap();
        let next = cell(&a).alarm().unwrap();
        let asked_for = now_ms() + 60_000;
        assert_eq!(a.ask_cron("shop", "job", Some(asked_for)).await.status, 204);

        // From another node, once at a time.
        assert_eq!((change(&b, CronEdit::Run).await, change(&b, CronEdit::Run).await), (200, 409));
        idle(&a).await;
        assert_eq!((app.runs().len(), cell(&a).alarm(), bed.wakes()), (1, Some(asked_for), 1), "the app's own time is kept");
        assert!(past(&a)[0].manual && past(&a)[0].error.is_none());
        a.crons.saving("shop", &id()).lock().unwrap().take();
        a.ask_cron("shop", "job", None).await;

        // It fails: tried again, and running it by hand is that next try.
        app.status.store(500, Ordering::SeqCst);
        change(&a, CronEdit::Run).await;
        idle(&a).await;
        app.status.store(200, Ordering::SeqCst);
        change(&a, CronEdit::Run).await;
        idle(&a).await;
        let runs = app.runs();
        assert_eq!((runs[1].0, runs[1].1, runs[2]), (runs[2].0, 1, (runs[1].0, 2)));
        assert_eq!((cell(&a).alarm(), owed(&cell(&a)), bed.wakes()), (Some(next), None, 1));

        // Only so many are kept, the latest.
        for n in 0..RUNS_KEPT as u64 {
            let c = cell(&a);
            blocking(move || c.write_all(vec![Op::Put(run_key(n).into_bytes(), 0, b"{}".to_vec())]).map_err(|e| e.msg)).await.unwrap();
        }
        change(&a, CronEdit::Run).await;
        idle(&a).await;
        let mut keys = Vec::new();
        cell(&a).scan(RUNS.as_bytes(), |k, _| {
            keys.push(k.to_vec());
            true
        })
        .unwrap();
        assert_eq!((keys.len(), &keys[0]), (RUNS_KEPT, &run_key(4).into_bytes()));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_paused_job_waits() {
        let (bed, app) = (Bed::new("pause"), App::new(300));
        let a = bed.node("a", &app).await;
        a.set_crons("shop", jobs("* * * * *")).await.unwrap();
        // Paused while it runs and fails: that run ends, and isn't tried again.
        app.status.store(500, Ordering::SeqCst);
        due(&a, this_minute() - MIN).await;
        a.fire_cron("shop", &id()).await;
        // A pause before the app has it stops the run.
        for _ in 0..500 {
            if !app.runs().is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        assert_eq!(change(&a, CronEdit::Pause).await, 200);
        idle(&a).await;
        let quiet = |n: usize| assert_eq!((app.runs().len(), cell(&a).alarm(), owed(&cell(&a)), bed.wakes()), (n, None, None, 0));
        quiet(1);

        // Neither a deploy nor the app starts it, nor an alarm a node of an
        // older version sets.
        a.set_crons("shop", jobs("*/2 * * * *")).await.unwrap();
        assert_eq!(a.ask_cron("shop", "job", Some(5)).await.status, 204);
        quiet(1);
        due(&a, now_ms() - 1).await;
        a.fire_cron("shop", &id()).await;
        idle(&a).await;
        quiet(1);

        // By hand it runs, once.
        assert_eq!(change(&a, CronEdit::Run).await, 200);
        idle(&a).await;
        quiet(2);

        // The app asked for a time meanwhile: due once it is resumed.
        tokio::time::sleep(ASK_EVERY).await;
        a.ask_cron("shop", "job", Some(6)).await;
        app.status.store(200, Ordering::SeqCst);
        assert_eq!(change(&a, CronEdit::Resume).await, 200);
        a.fire_cron("shop", &id()).await;
        idle(&a).await;
        assert_eq!(app.runs().len(), 3);
        assert!(cell(&a).alarm().unwrap() > now_ms());
        assert_eq!(bed.wakes(), 1);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_paused_node_hands_its_jobs_over() {
        let (bed, on_a, on_b) = (Bed::new("paused"), App::new(0), App::new(0));
        let (a, b) = (bed.node("a", &on_a).await, bed.node("b", &on_b).await);
        a.set_crons("shop", jobs("* * * * *")).await.unwrap();
        b.set_crons("shop", jobs("* * * * *")).await.unwrap();
        let at = this_minute();
        due(&a, at).await;
        on_a.ready.store(false, Ordering::SeqCst);
        a.fire_cron("shop", &id()).await;
        b.fire_cron("shop", &id()).await;
        idle(&b).await;
        assert_eq!((on_a.runs().len(), on_b.runs()), (0, vec![(at, 1)]));
        assert!(bed.store.exists(&wake_key("shop", CRON, &id(), cell(&b).alarm().unwrap())).unwrap());
    }
}
