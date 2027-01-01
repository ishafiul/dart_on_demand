//! Waits on the deploy service for changes people make to apps' data
//! (`GET /v1/node/work`), makes them and answers. See `store::work`.

use std::sync::Arc;
use std::time::Duration;

use store::work::{Done, Job, Task};
use tokio::sync::Semaphore;

use super::Node;
use crate::catalog::secrets::Service;
use crate::platform::objects::Deliver;

/// How long the service may hold a request open, in seconds.
const WAIT: u64 = 25;
/// Jobs done at once.
const AT_ONCE: usize = 8;
/// Between tries while the service can't be reached (the report says so).
const RETRY: Duration = Duration::from_secs(5);
/// Between tries with a deploy service that gives no work yet.
const OLD_SERVICE: Duration = Duration::from_secs(300);
/// A job is a page of keys and values at most.
const MAX_JOB: u64 = 32 << 20;

struct Client {
    api: Service,
    auth: String,
    agent: ureq::Agent,
}

enum Next {
    Job(Job),
    Nothing,
    /// The service is older than this node.
    NoSuchThing,
}

impl Client {
    fn next(&self, node: &str) -> Result<Next, String> {
        let url = format!("{}/v1/node/work?node={node}&wait={WAIT}", self.api.url());
        let mut resp = self.agent.get(url).header("authorization", &self.auth).call().map_err(|e| e.to_string())?;
        match resp.status().as_u16() {
            200 => resp.body_mut().with_config().limit(MAX_JOB).read_json().map(Next::Job).map_err(|e| e.to_string()),
            204 => Ok(Next::Nothing),
            404 => Ok(Next::NoSuchThing),
            s => Err(format!("answered {s}")),
        }
    }

    fn answer(&self, id: &str, done: &Done) {
        let url = format!("{}/v1/node/work/{id}", self.api.url());
        // Whoever asked hears that it may or may not have been done.
        let _ = self.agent.post(url).header("authorization", &self.auth).send_json(done);
    }
}

/// Checking a version takes the supervisor; all else is about stored data.
async fn work(node: &Node, app: &str, task: serde_json::Value) -> Done {
    match serde_json::from_value(task.clone()) {
        Ok(Task::Check { manifest }) if manifest.app == app => {
            match node.supervisor.check(*manifest, &node.apps).await {
                Ok(took) => Done::ok(serde_json::json!({ "ready_ms": took.as_millis() as u64 })),
                Err(e) => Done::error(409, e),
            }
        }
        _ => node.supervisor.platform.work(app, task).await,
    }
}

pub async fn run(node: Arc<Node>, api: Service, token: String) {
    let agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_global(Some(Duration::from_secs(WAIT + 35)))
        .build()
        .into();
    let client = Arc::new(Client { api, auth: format!("Bearer {token}"), agent });
    let deliver = super::objects::Delivery(Arc::downgrade(&node));
    let room = Arc::new(Semaphore::new(AT_ONCE));
    let id = node.supervisor.platform.kv.node().to_string();
    // A thread of its own waits: one of tokio's would hold up the node's stop
    // until the service answers.
    let (ask, asks) = std::sync::mpsc::channel::<()>();
    let (tell, mut answers) = tokio::sync::mpsc::channel(1);
    let c = client.clone();
    std::thread::Builder::new()
        .name("data-work".into())
        .spawn(move || while asks.recv().is_ok() && tell.blocking_send(c.next(&id)).is_ok() {})
        .expect("spawn data work");
    loop {
        // A paused node takes none, nor one that stops.
        if !deliver.ready() {
            tokio::time::sleep(Duration::from_secs(1)).await;
            continue;
        }
        let Ok(place) = room.clone().acquire_owned().await else { return };
        if ask.send(()).is_err() {
            return;
        }
        match answers.recv().await {
            Some(Ok(Next::Job(job))) => {
                let (node, c) = (node.clone(), client.clone());
                // Since it asked, it may have been told to pause or stop.
                let ready = deliver.ready();
                tokio::spawn(async move {
                    let done = match ready {
                        true => work(&node, &job.app, job.task).await,
                        false => Done::error(503, "the node is stopping or paused, and nothing was changed; try again"),
                    };
                    let _ = tokio::task::spawn_blocking(move || c.answer(&job.id, &done)).await;
                    drop(place);
                });
            }
            Some(Ok(Next::Nothing)) => {}
            Some(Ok(Next::NoSuchThing)) => tokio::time::sleep(OLD_SERVICE).await,
            Some(Err(_)) => tokio::time::sleep(RETRY).await,
            None => return,
        }
    }
}
