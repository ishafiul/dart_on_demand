//! Shares visitors' requests between the nodes. It runs on the main node,
//! where they come in, once an admin turned it on (on the Fleet page) and
//! there are other nodes; everywhere else, and for a server with one node, a
//! request never gets here.
//!
//! - [`choose`]: which node gets a request.
//! - `pass`: sends it there, over the encrypted link between nodes.
//! - `serve`: the other end: answers what another node passes on.
//!
//! **Sent once.** A request goes to a second node only when no app has seen
//! it: the first one couldn't be reached, or said it didn't take it (an
//! `x-dod-refused` only nodes can set). Once it may have reached an app, a
//! broken connection is a 502, as with an app on this node that dies.

pub mod choose;
mod pass;
mod serve;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use bytes::Bytes;
use http_body_util::Full;
use tokio::sync::watch;

pub use choose::{Id, Kind, Refusal};
pub(crate) use pass::{pass, tunnel, Passed};
pub use pass::Relay;
pub(crate) use serve::{refused_by, why, Place, Via};

use crate::node::Node;
use crate::platform::kv::peer::FRONT;
use crate::telemetry::log::{log, Event};
use choose::{Choice, Load};

/// How often each node is asked for its load, and how long it may take.
const ASK_EVERY: Duration = Duration::from_secs(1);
const ASK_WITHIN: Duration = Duration::from_millis(2500);

/// Set by a node that didn't take a request, with why ([`Refusal::name`]).
pub(crate) const REFUSED: &str = "x-dod-refused";
/// The app a passed request is for, its visitor's address, and the place that
/// was kept for it.
const APP: &str = "x-dod-app";
const CLIENT: &str = "x-dod-client";
const TICKET: &str = "x-dod-ticket";

#[derive(Default)]
pub struct Router {
    on: AtomicBool,
    choice: Mutex<Choice>,
    /// Ends what still runs at a node once it's lost. By node.
    lost: Mutex<HashMap<Id, watch::Sender<bool>>>,
    asking: Mutex<HashMap<Id, ()>>,
    places: serve::Places,
}

/// A request counted at a node until this drops.
pub(crate) struct There {
    router: Weak<Node>,
    app: String,
    pub id: Id,
    kind: Kind,
}

impl Drop for There {
    fn drop(&mut self) {
        if let Some(n) = self.router.upgrade() {
            n.router.choice.lock().unwrap().done(&self.app, &self.id, self.kind);
        }
    }
}

impl Router {
    /// Whether requests are shared now.
    pub fn on(&self) -> bool {
        self.on.load(Ordering::Relaxed)
    }

    /// Requests of visitors at other nodes now.
    pub fn away(&self) -> usize {
        self.choice.lock().unwrap().away()
    }

    /// Waits up to `most` for requests that other nodes work on.
    pub async fn finish(&self, most: Duration) {
        let until = Instant::now() + most;
        while self.away() > 0 && Instant::now() < until {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    /// Ends when `node` is lost.
    fn gone(&self, node: &Id) -> impl std::future::Future<Output = ()> + Send + 'static {
        let mut lost = self.lost.lock().unwrap().entry(node.clone()).or_insert_with(|| watch::Sender::new(false)).subscribe();
        async move {
            // Dropped: the node left the list.
            let _ = lost.wait_for(|l| *l).await;
        }
    }
}

/// The node for a request of `app`, counted there; None: no (other) node can
/// take it.
pub(crate) fn pick(node: &Arc<Node>, app: &str, kind: Kind, most: Option<usize>, tried: &[Id]) -> Option<There> {
    let runs = |l: &Load| node.apps.catalog.runs_on(app, &l.target, &l.dart);
    let id = node.router.choice.lock().unwrap().pick(app, kind, most.unwrap_or(1), tried, runs, Instant::now())?;
    Some(There { router: Arc::downgrade(node), app: app.into(), id, kind })
}

pub(crate) fn is_here(node: &Node, id: &Id) -> bool {
    **id == *node.supervisor.platform.kv.node()
}

pub(crate) fn refused(node: &Node, app: &str, id: &Id, why: Refusal) {
    node.router.choice.lock().unwrap().refused(app, id, why, Instant::now());
}

/// Answers other nodes, and follows their load while requests are shared.
pub async fn run(node: Arc<Node>) {
    let n = Arc::downgrade(&node);
    node.supervisor.platform.set_front(Box::new(move || serve::front(n.clone())));
    let link = node.supervisor.platform.kv.link().clone();
    let here: Id = node.supervisor.platform.kv.node().into();
    let mut tick = tokio::time::interval(ASK_EVERY);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        let list = link.others();
        let on = list.share && !list.peers.is_empty();
        if node.router.on.swap(on, Ordering::Relaxed) != on {
            log(Event::Info, "-", match on {
                true => "nodes: sharing visitors' requests with the others",
                false => "nodes: not sharing visitors' requests any more",
            });
        }
        let r = &node.router;
        if !on {
            continue;
        }
        let others: Vec<Id> = list.peers.iter().map(|p| p.node.as_str().into()).collect();
        let now = Instant::now();
        let (lost, start) = {
            let mut c = r.choice.lock().unwrap();
            c.set_nodes(&here, &others, now);
            c.loaded(&here, serve::load(&node), now);
            let rules = |app: &str| node.apps.catalog.request_rules(app).max_nodes.unwrap_or(1);
            let start = c.look(rules, |app, l| node.apps.catalog.runs_on(app, &l.target, &l.dart), now);
            (c.lost(now), start)
        };
        {
            let mut ends = r.lost.lock().unwrap();
            ends.retain(|id, _| others.contains(id));
            for id in lost {
                if let Some(end) = ends.remove(&id) {
                    if end.receiver_count() > 0 {
                        let name = list.peers.iter().find(|p| *p.node == *id).map_or("", |p| &p.name);
                        log(Event::Warn, "-", format!("nodes: {name} says nothing any more: giving up the requests it had"));
                    }
                    end.send_replace(true);
                }
            }
        }
        for (app, id) in start {
            log(Event::Info, &app, "busy: starting it on another machine too");
            let n = node.clone();
            tokio::spawn(async move { pass::start(&n, &app, &id).await });
        }
        for id in others {
            if r.asking.lock().unwrap().insert(id.clone(), ()).is_some() {
                continue;
            }
            let (node, link) = (node.clone(), link.clone());
            tokio::spawn(async move {
                let req = hyper::Request::get("/").header(FRONT, "load").body(Full::<Bytes>::default()).expect("a fixed request");
                let said = link.send(&format!("node://{id}"), req, ASK_WITHIN, 4 << 20).await;
                // An older node answers 404: it takes no requests.
                let load = said.ok().filter(|r| r.status().is_success()).and_then(|r| serde_json::from_slice::<Load>(r.body()).ok());
                if let Some(l) = load {
                    node.router.choice.lock().unwrap().loaded(&id, l, Instant::now());
                }
                node.router.asking.lock().unwrap().remove(&id);
            });
        }
    }
}
