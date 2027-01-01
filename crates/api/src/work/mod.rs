//! Changes to what apps store, asked for in the console or with `dod`.
//!
//! Only nodes write that data, and they only call out: each waits on
//! `GET /v1/node/work`. A request here hands its [`Task`] to one of them,
//! the one that has the data when it can, and waits for the answer. Any
//! other node passes it on to the owner itself.
//!
//! Nothing is kept: a task is handed out at most once, and a request that
//! gets no answer in time says that the change may or may not be made.

mod handlers;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value;
use store::bucket::Manifest;
use store::work::{Done, Job, Task, UNKNOWN};
use tokio::sync::{oneshot, Notify};

use crate::audit::{self, Event};
use crate::auth::AuthUser;
use crate::entity::{app, team};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
pub use handlers::router;

/// How long a request waits for a node to do its task.
const ANSWER_WITHIN: Duration = Duration::from_millis(if cfg!(test) { 300 } else { 30_000 });
/// How long it waits for a node to take it.
const TAKEN_WITHIN: Duration = Duration::from_millis(if cfg!(test) { 100 } else { 10_000 });
/// How long a node may take to check a version: it may download the build
/// first, and the app may take long to start.
const CHECKED_WITHIN: Duration = Duration::from_millis(if cfg!(test) { 300 } else { 180_000 });
/// A node asks again at once after each answer: gone for longer than this,
/// it isn't there.
const BETWEEN_ASKS: Duration = Duration::from_secs(5);
/// Most tasks at a time. Each may hold megabytes.
const MOST: usize = 32;

#[derive(Clone, Default)]
pub struct WorkFeed(Arc<Feed>);

#[derive(Default)]
struct Feed {
    state: Mutex<State>,
    added: Notify,
}

#[derive(Default)]
struct State {
    waiting: Vec<Waiting>,
    /// Handed out, by id: to which node, and who waits for the answer.
    taken: HashMap<String, (String, oneshot::Sender<Done>)>,
    /// By node name.
    nodes: HashMap<String, Seen>,
}

struct Waiting {
    job: Job,
    /// Only for the node with this id.
    to: Option<String>,
    answer: oneshot::Sender<Done>,
}

struct Seen {
    /// What it calls itself in the bucket.
    id: String,
    asking: usize,
    last: Instant,
}

impl Seen {
    fn here(&self) -> bool {
        self.asking > 0 || self.last.elapsed() < BETWEEN_ASKS
    }
}

/// Why a task wasn't done.
#[derive(Debug)]
pub struct Failed {
    error: ApiError,
    /// A node had it, so part or all of it may be done.
    reached: bool,
    /// The node that had it and didn't answer in time.
    late: Option<String>,
}

/// What a change is called in the audit log. No names from the app's data:
/// they can be its visitors'.
pub struct Change {
    /// `data.kv.set`
    pub action: &'static str,
    /// What it is about, like the store.
    pub on: String,
}

/// Has a node change what an app stores, and records it. `detail` words
/// what was done, from the result. A queue is changed in parts, until none
/// is left; `changed` is then of all of them.
pub async fn change(
    s: &AppState,
    me: &AuthUser,
    (app, team): (&app::Model, &team::Model),
    owner: Option<&str>,
    what: Change,
    task: Task,
    detail: impl FnOnce(&Value) -> String,
) -> ApiResult<Value> {
    let mut next = Some(task);
    let mut total = 0;
    let done = loop {
        let Some(task) = next.take() else { unreachable!("set for every round") };
        let again = matches!(task, Task::QueueEdit { .. }).then(|| task.clone());
        match s.work.run(&app.name, owner, task).await {
            Err(f) => break Err(Failed { reached: f.reached || total > 0, ..f }),
            Ok(mut v) => {
                let changed = v["changed"].as_u64().unwrap_or(0);
                total += changed;
                if v["more"] == true && changed > 0 && again.is_some() {
                    next = again;
                    continue;
                }
                if v["changed"].is_u64() {
                    v["changed"] = total.into();
                }
                break Ok(v);
            }
        }
    };
    let said = match &done {
        Ok(v) => detail(v),
        Err(f) if f.reached => format!("failed: {}", f.error),
        Err(_) => return done.map_err(|f| f.error),
    };
    let detail = format!("{}: {said}", what.on);
    audit::record(&s.db, Event { user_id: Some(me.id()), team_id: Some(team.id), app: Some(&app.name), action: what.action, detail }).await?;
    done.map_err(|f| f.error)
}

/// A node's open request.
struct Asking<'a> {
    feed: &'a Feed,
    node: &'a str,
}

impl Drop for Asking<'_> {
    fn drop(&mut self) {
        if let Some(n) = self.feed.state.lock().unwrap().nodes.get_mut(self.node) {
            n.asking -= 1;
            n.last = Instant::now();
        }
    }
}

/// Takes a task back when nobody waits for its answer any more.
struct Pending<'a> {
    feed: &'a Feed,
    id: String,
}

impl Drop for Pending<'_> {
    fn drop(&mut self) {
        let mut s = self.feed.state.lock().unwrap();
        s.waiting.retain(|w| w.job.id != self.id);
        s.taken.remove(&self.id);
    }
}

impl WorkFeed {
    /// Has a node start the version `m` without making it live. An error if
    /// it doesn't start, or no node can say: then it isn't to be deployed.
    pub async fn check(&self, m: &Manifest) -> ApiResult<()> {
        let task = Task::Check { manifest: Box::new(m.clone()) };
        match self.run_within(&m.app, None, task, CHECKED_WITHIN).await {
            Ok(_) => Ok(()),
            Err(Failed { error: ApiError::Conflict(why), .. }) => {
                Err(ApiError::Conflict(format!("the new version didn't start, so it wasn't deployed: {why}")))
            }
            Err(Failed { late: Some(node), .. }) => Err(ApiError::Unavailable(format!(
                "nothing was deployed: node {node} didn't say in time whether the new version starts. Try again, or deploy without the check"
            ))),
            Err(Failed { error, .. }) => {
                Err(ApiError::Unavailable(format!("nothing was deployed, as the new version couldn't be checked: {error}. Try again, or deploy without the check")))
            }
        }
    }

    /// Has a node do `task` for `app`: the one called `owner` if it is
    /// there. Its result, or its refusal as an error.
    async fn run(&self, app: &str, owner: Option<&str>, task: Task) -> Result<Value, Failed> {
        self.run_within(app, owner, task, ANSWER_WITHIN).await
    }

    async fn run_within(&self, app: &str, owner: Option<&str>, task: Task, within: Duration) -> Result<Value, Failed> {
        let not_sent = |error| Failed { error, reached: false, late: None };
        let id = crate::auth::token::random_id();
        let (answer, mut answered) = oneshot::channel();
        {
            let mut s = self.0.state.lock().unwrap();
            if !s.nodes.values().any(Seen::here) {
                return Err(not_sent(ApiError::Unavailable(
                    "no node can do this now: they are offline, paused or run an older version (update them)".into(),
                )));
            }
            if s.waiting.len() + s.taken.len() >= MOST {
                return Err(not_sent(ApiError::TooMany("too many changes at once; try again in a few seconds".into(), 3)));
            }
            let to = owner.filter(|o| s.nodes.values().any(|n| n.here() && n.id == **o)).map(str::to_string);
            let task = serde_json::to_value(task).map_err(|e| not_sent(ApiError::Internal(e.to_string())))?;
            s.waiting.push(Waiting { job: Job { id: id.clone(), app: app.into(), task }, to, answer });
        }
        let pending = Pending { feed: &self.0, id };
        self.0.added.notify_waiters();
        let taken = || self.0.state.lock().unwrap().taken.get(&pending.id).map(|(node, _)| node.clone());
        let mut done = tokio::time::timeout(TAKEN_WITHIN, &mut answered).await;
        if done.is_err() && taken().is_some() {
            done = tokio::time::timeout(within - TAKEN_WITHIN, &mut answered).await;
        }
        let taken = taken();
        match done {
            Ok(Ok(done)) => result(done).map_err(|error| Failed { error, reached: true, late: None }),
            _ => Err(Failed { reached: taken.is_some(), late: taken.clone(), error: ApiError::Unavailable(match taken {
                Some(node) => format!("node {node} didn't answer in time: the change may or may not have been made"),
                None => "no node took this in time, so nothing was changed; try again".into(),
            }) }),
        }
    }

    /// The next task for `node`, which calls itself `id` in the bucket;
    /// waits up to `wait` for one.
    async fn next(&self, node: &str, id: &str, wait: Duration) -> Option<Job> {
        {
            let mut s = self.0.state.lock().unwrap();
            let seen = s.nodes.entry(node.into()).or_insert_with(|| Seen { id: String::new(), asking: 0, last: Instant::now() });
            seen.id = id.into();
            seen.asking += 1;
        }
        let _asking = Asking { feed: &self.0, node };
        let until = tokio::time::Instant::now() + wait;
        loop {
            // Before looking, so nothing added in between is missed.
            let added = self.0.added.notified();
            tokio::pin!(added);
            added.as_mut().enable();
            if let Some(job) = self.take(node, id) {
                return Some(job);
            }
            tokio::time::timeout_at(until, added).await.ok()?;
        }
    }

    fn take(&self, node: &str, id: &str) -> Option<Job> {
        let mut s = self.0.state.lock().unwrap();
        let at = s.waiting.iter().position(|w| w.to.as_deref().is_none_or(|to| to == id))?;
        let w = s.waiting.remove(at);
        s.taken.insert(w.job.id.clone(), (node.into(), w.answer));
        Some(w.job)
    }

    /// `node` did a task it was handed. False: nobody waits for it.
    fn done(&self, node: &str, id: &str, done: Done) -> bool {
        let mut s = self.0.state.lock().unwrap();
        if s.taken.get(id).is_none_or(|(to, _)| to != node) {
            return false;
        }
        s.taken.remove(id).is_some_and(|(_, answer)| answer.send(done).is_ok())
    }
}

fn result(done: Done) -> ApiResult<Value> {
    let msg = || done.body["error"].as_str().unwrap_or("the node refused it").to_string();
    Err(match done.status {
        200 => return Ok(done.body),
        400 => ApiError::BadRequest(msg()),
        404 => ApiError::NotFound(msg()),
        // No more room: 507 on the app's own socket.
        409 | 507 => ApiError::Conflict(msg()),
        413 => ApiError::TooLarge(msg()),
        429 => ApiError::TooMany(msg(), 60),
        UNKNOWN => ApiError::Unavailable("the node that has this runs an older version: update it first".into()),
        _ => ApiError::Unavailable(msg()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const LONG: Duration = Duration::from_secs(10);

    fn task() -> Task {
        Task::KvDelete { binding: "CACHE".into(), key: "k".into() }
    }

    fn start(f: &WorkFeed, owner: Option<&'static str>) -> tokio::task::JoinHandle<Result<Value, Failed>> {
        let f = f.clone();
        tokio::spawn(async move { f.run("shop", owner, task()).await })
    }

    #[tokio::test]
    async fn a_waiting_node_does_it_and_answers() {
        let f = WorkFeed::default();
        let e = f.run("shop", None, task()).await.unwrap_err().error.to_string();
        assert!(e.contains("no node can do this"), "{e}");

        let node = {
            let f = f.clone();
            tokio::spawn(async move { f.next("node-1", "n1", LONG).await })
        };
        tokio::task::yield_now().await;
        let asked = start(&f, None);
        let job = node.await.unwrap().unwrap();
        assert_eq!((job.app.as_str(), job.task["do"].as_str()), ("shop", Some("kv_delete")));
        assert!(!f.done("node-2", &job.id, Done::ok(Value::Null)), "another node can't answer for it");
        assert!(f.done("node-1", &job.id, Done::ok(serde_json::json!({ "n": 1 }))));
        assert_eq!(asked.await.unwrap().unwrap()["n"], 1);
        assert!(!f.done("node-1", &job.id, Done::ok(Value::Null)), "once");

        // It is between two requests: the task waits for it.
        let asked = start(&f, None);
        tokio::task::yield_now().await;
        let job = f.next("node-1", "n1", LONG).await.unwrap();
        f.done("node-1", &job.id, Done::error(429, "used up"));
        assert!(matches!(asked.await.unwrap(), Err(Failed { error: ApiError::TooMany(m, _), reached: true, .. }) if m == "used up"));
    }

    #[tokio::test]
    async fn the_owner_gets_it_if_it_is_there() {
        let f = WorkFeed::default();
        assert!(f.next("node-1", "n1", Duration::ZERO).await.is_none());
        assert!(f.next("node-2", "n2", Duration::ZERO).await.is_none());
        let asked = start(&f, Some("n2"));
        tokio::task::yield_now().await;
        assert!(f.next("node-1", "n1", Duration::from_millis(20)).await.is_none(), "left for its owner");
        let job = f.next("node-2", "n2", LONG).await.unwrap();
        f.done("node-2", &job.id, Done::ok(Value::Null));
        asked.await.unwrap().unwrap();
        // An owner that is gone: any node.
        let asked = start(&f, Some("n9"));
        tokio::task::yield_now().await;
        let job = f.next("node-1", "n1", LONG).await.unwrap();
        // Whoever asked went away: nothing is left behind.
        asked.abort();
        let _ = asked.await;
        assert!(!f.done("node-1", &job.id, Done::ok(Value::Null)));
        assert!(f.0.state.lock().unwrap().taken.is_empty());
    }

    #[tokio::test]
    async fn says_whether_it_may_have_happened() {
        let f = WorkFeed::default();
        assert!(f.next("node-1", "n1", Duration::ZERO).await.is_none());
        let e = f.run("shop", None, task()).await.unwrap_err().error.to_string();
        assert!(e.contains("nothing was changed"), "{e}");
        let asked = start(&f, None);
        tokio::task::yield_now().await;
        f.next("node-1", "n1", LONG).await.unwrap();
        let e = asked.await.unwrap().unwrap_err().error.to_string();
        assert!(e.contains("node-1") && e.contains("may or may not"), "{e}");
    }
}
