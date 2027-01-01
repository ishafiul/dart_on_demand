//! Which node gets a request. No clock and no network here: the rules, over
//! what each node last said and what was sent to it since.
//!
//! Each app has a list of nodes that take its requests, one at first:
//! - it runs somewhere: that node; nowhere: the least busy one;
//! - every node on the list is full, or its copies use all the CPU they can:
//!   one more, up to the app's `max_nodes`;
//! - one fewer would do for a while: the last one leaves the list. Its copies
//!   stop when they are idle, as always.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

pub type Id = Arc<str>;

/// A node that said nothing for this long gets no new requests...
pub const SILENT: Duration = Duration::from_secs(3);
/// ...and after this long, those it still has are given up.
pub const LOST: Duration = Duration::from_secs(10);
/// Percentage points by which another node must be freer than this one to
/// start an app there: here, its requests need no extra way.
const HERE_FIRST: f32 = 10.0;
/// What an app that was just sent to a node may add to its load.
const START_COSTS: f32 = 5.0;
/// Full: an app's copies use this share of the CPU they can, and no more can
/// start. Under the share at which a node adds copies, they'd never be.
const HOT: f64 = 0.85;
/// The same when the machine's CPU is all in use: each gets less then.
const HOT_CROWDED: f64 = 0.4;
const CROWDED: f32 = 90.0;
/// Looks in a row (one a second) that an app is that busy before it gets
/// another node, and that one node fewer would do before it loses one.
const HOT_LOOKS: u32 = 2;
const QUIET_LOOKS: u32 = 30;
/// "Would do": the others would be at most this busy.
const QUIET: f64 = 0.6;
/// A node that was just added has this long to start the app.
const STARTS_WITHIN: Duration = Duration::from_secs(15);
/// An app nobody asked for is forgotten after this long.
const FORGET: Duration = Duration::from_secs(60);

/// What a node says about itself once a second.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Load {
    pub stopping: bool,
    pub paused: bool,
    /// What it runs builds for, and with.
    pub target: String,
    pub dart: String,
    /// Percent in use, of the whole machine.
    pub cpu: f32,
    pub memory: f32,
    /// Requests one copy works on at once, unless its app says otherwise.
    pub max_in_flight: usize,
    /// The apps that run there.
    pub apps: HashMap<String, AppLoad>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AppLoad {
    /// Copies that take requests.
    pub copies: usize,
    /// Requests they work on, without WebSockets.
    pub busy: usize,
    pub sockets: usize,
    /// Requests they can work on at once.
    pub places: usize,
    /// Copies it could have there now.
    pub copies_most: usize,
    /// Cores they use, and that one can.
    pub cpu: f64,
    pub per_copy: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Request,
    Socket,
}

/// Why a node didn't take a request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Every copy works on `max_in_flight` requests.
    Full,
    Paused,
    Stopping,
    /// It doesn't know the app (yet).
    Gone,
    /// The app didn't start, or keeps crashing.
    Failed,
}

impl Refusal {
    const ALL: [(Refusal, &str); 5] = [
        (Refusal::Full, "full"),
        (Refusal::Paused, "paused"),
        (Refusal::Stopping, "stopping"),
        (Refusal::Gone, "gone"),
        (Refusal::Failed, "failed"),
    ];

    pub fn name(self) -> &'static str {
        Refusal::ALL.iter().find(|(r, _)| *r == self).map_or("full", |(_, n)| n)
    }

    pub fn from_name(n: &str) -> Option<Refusal> {
        Refusal::ALL.iter().find(|(_, name)| *name == n).map(|(r, _)| *r)
    }
}

/// This node's own requests at another one.
#[derive(Default, Clone, Copy)]
struct Ours {
    requests: usize,
    sockets: usize,
    /// How many of them its last load counted.
    requests_told: usize,
    sockets_told: usize,
}

struct Node {
    id: Id,
    here: bool,
    load: Option<Load>,
    at: Instant,
    /// It refused or couldn't be reached since it last said how it is.
    off: bool,
    ours: HashMap<String, Ours>,
    /// Apps sent there to start since its last load.
    starting: usize,
}

/// The nodes that take an app's requests.
struct Spread {
    nodes: Vec<Id>,
    /// When the last of them was added.
    added: Instant,
    used: Instant,
    hot: u32,
    quiet: u32,
    /// Where it didn't start, and until when that counts.
    avoid: Vec<(Id, Instant)>,
}

#[derive(Default)]
pub struct Choice {
    nodes: Vec<Node>,
    apps: HashMap<String, Spread>,
}

/// How full a node is with an app; smaller is better.
#[derive(Debug)]
struct Fill {
    room: bool,
    running: bool,
    /// Per copy.
    first: f64,
    then: f64,
}

impl Node {
    fn app(&self, app: &str) -> Option<&AppLoad> {
        self.load.as_ref()?.apps.get(app).filter(|a| a.copies > 0)
    }

    fn fill(&self, app: &str, kind: Kind) -> Fill {
        let said = self.app(app);
        let ours = self.ours.get(app).copied().unwrap_or_default();
        let (busy, sockets) = said.map_or((0, 0), |a| (a.busy, a.sockets));
        let busy = busy.saturating_sub(ours.requests_told) + ours.requests;
        let sockets = sockets.saturating_sub(ours.sockets_told) + ours.sockets;
        let copies = said.map_or(1, |a| a.copies) as f64;
        let places = said.map_or_else(|| self.load.as_ref().map_or(0, |l| l.max_in_flight), |a| a.places);
        let (busy_each, sockets_each) = (busy as f64 / copies, sockets as f64 / copies);
        let (first, then) = match kind {
            Kind::Request => (busy_each, sockets_each),
            Kind::Socket => (sockets_each, busy_each),
        };
        Fill { room: busy < places, running: said.is_some(), first, then }
    }

    /// How busy the machine is, in percent.
    fn load(&self) -> f32 {
        let l = self.load.as_ref().map_or(100.0, |l| l.cpu.max(l.memory));
        l + self.starting as f32 * START_COSTS - if self.here { HERE_FIRST } else { 0.0 }
    }

    fn ready(&self, now: Instant) -> bool {
        let fresh = self.here || now.duration_since(self.at) < SILENT;
        !self.off && fresh && self.load.as_ref().is_some_and(|l| !l.paused && !l.stopping)
    }

    /// The app's copies use all the CPU they can, and can't be more.
    fn hot(&self, app: &str) -> bool {
        let Some(a) = self.app(app) else { return false };
        let crowded = self.load.as_ref().is_some_and(|l| l.cpu >= CROWDED);
        let share = a.cpu / (a.copies as f64 * a.per_copy).max(0.01);
        a.copies >= a.copies_most && share >= if crowded { HOT_CROWDED } else { HOT }
    }
}

fn least<'a>(nodes: impl Iterator<Item = &'a Node>, app: &str, kind: Kind) -> Option<&'a Node> {
    nodes.map(|n| (n, n.fill(app, kind))).min_by(|(a, x), (b, y)| {
        let warm = y.running.cmp(&x.running);
        warm.then(x.first.total_cmp(&y.first)).then(x.then.total_cmp(&y.then)).then(b.here.cmp(&a.here))
    }).map(|(n, _)| n)
}

fn freest<'a>(nodes: impl Iterator<Item = &'a Node>) -> Option<&'a Node> {
    nodes.min_by(|a, b| a.load().total_cmp(&b.load()).then(b.here.cmp(&a.here)))
}

impl Choice {
    /// The nodes there are now; `here` is this one.
    pub fn set_nodes(&mut self, here: &str, others: &[Id], now: Instant) {
        self.nodes.retain(|n| n.here || others.contains(&n.id));
        let new = std::iter::once((Id::from(here), true)).chain(others.iter().map(|o| (o.clone(), false)));
        for (id, here) in new {
            if !self.nodes.iter().any(|n| n.id == id) {
                self.nodes.push(Node { id, here, load: None, at: now, off: false, ours: HashMap::new(), starting: 0 });
            }
        }
    }

    fn node(&mut self, id: &str) -> Option<&mut Node> {
        self.nodes.iter_mut().find(|n| &*n.id == id)
    }

    /// `id` said how it is.
    pub fn loaded(&mut self, id: &str, load: Load, now: Instant) {
        let Some(n) = self.node(id) else { return };
        n.load = Some(load);
        n.at = now;
        n.off = false;
        n.starting = 0;
        n.ours.retain(|_, o| o.requests + o.sockets > 0);
        for o in n.ours.values_mut() {
            (o.requests_told, o.sockets_told) = (o.requests, o.sockets);
        }
    }

    /// Nodes (not this one) that said nothing for so long that what they
    /// still work on is lost.
    pub fn lost(&self, now: Instant) -> Vec<Id> {
        self.nodes.iter().filter(|n| !n.here && now.duration_since(n.at) >= LOST).map(|n| n.id.clone()).collect()
    }

    /// Picks the node for a request (and counts it there; see [`Choice::done`]):
    /// none when no node that wasn't `tried` can take it. `most`: the app's
    /// `max_nodes`; `runs`: whether a node can run its build.
    pub fn pick(&mut self, app: &str, kind: Kind, most: usize, tried: &[Id], runs: impl Fn(&Load) -> bool, now: Instant) -> Option<Id> {
        let spread = self.apps.entry(app.to_string()).or_insert_with(|| Spread {
            nodes: Vec::new(),
            added: now,
            used: now,
            hot: 0,
            quiet: 0,
            avoid: Vec::new(),
        });
        spread.used = now;
        spread.avoid.retain(|(_, until)| *until > now);
        let can = |n: &&Node| n.ready(now) && n.load.as_ref().is_some_and(&runs);
        let avoided = |n: &&Node| spread.avoid.iter().any(|(id, _)| *id == n.id);
        let mut usable: Vec<&Node> = self.nodes.iter().filter(can).filter(|n| !avoided(n)).collect();
        if usable.is_empty() && tried.is_empty() {
            usable = self.nodes.iter().filter(can).collect();
        }
        spread.nodes.retain(|id| usable.iter().any(|n| n.id == *id));
        spread.nodes.truncate(most.max(1));
        // It stopped there for being idle: maybe it runs elsewhere by now, for
        // a cron job or a durable object.
        let stopped = |id: &Id| usable.iter().any(|n| n.id == *id && n.app(app).is_none() && !n.ours.contains_key(app));
        if now.duration_since(spread.added) >= STARTS_WITHIN && spread.nodes.iter().all(stopped) {
            spread.nodes.clear();
        }
        let untried = |n: &&&Node| !tried.contains(&n.id);
        let mut picked = None;
        if spread.nodes.is_empty() {
            // Where it has most to do already, so it stays one process.
            let running = usable.iter().filter(untried).filter(|n| n.app(app).is_some()).max_by_key(|n| {
                let a = n.app(app).map_or(0, |a| a.busy + a.sockets);
                (a, n.here)
            });
            let n = running.copied().or_else(|| freest(usable.iter().filter(untried).copied()))?;
            spread.nodes.push(n.id.clone());
            (spread.added, spread.hot, spread.quiet) = (now, 0, 0);
            picked = Some(n.id.clone());
        }
        if picked.is_none() {
            let listed = spread.nodes.clone();
            let on = |n: &&&Node| listed.contains(&n.id);
            let room = |n: &&&Node| n.fill(app, kind).room;
            picked = least(usable.iter().filter(untried).filter(on).filter(room).copied(), app, kind).map(|n| n.id.clone());
            if picked.is_none() && spread.nodes.len() < most {
                let off = |n: &&&Node| !listed.contains(&n.id);
                let more = next(usable.iter().filter(untried).filter(off).copied(), app);
                if let Some(n) = more {
                    spread.nodes.push(n.id.clone());
                    (spread.added, spread.hot, spread.quiet) = (now, 0, 0);
                    picked = Some(n.id.clone());
                }
            }
            // All full, as far as known here: the node itself knows best.
            if picked.is_none() {
                picked = least(usable.iter().filter(untried).filter(on).copied(), app, kind).map(|n| n.id.clone());
            }
        }
        let id = picked?;
        let n = self.node(&id)?;
        if n.app(app).is_none() && !n.ours.contains_key(app) {
            n.starting += 1;
        }
        let ours = n.ours.entry(app.to_string()).or_default();
        match kind {
            Kind::Request => ours.requests += 1,
            Kind::Socket => ours.sockets += 1,
        }
        Some(id)
    }

    /// A request that was picked for `id` is over, or didn't go there.
    pub fn done(&mut self, app: &str, id: &str, kind: Kind) {
        let Some(o) = self.node(id).and_then(|n| n.ours.get_mut(app)) else { return };
        match kind {
            Kind::Request => o.requests = o.requests.saturating_sub(1),
            Kind::Socket => o.sockets = o.sockets.saturating_sub(1),
        }
    }

    /// `id` didn't take a request for `app`.
    pub fn refused(&mut self, app: &str, id: &str, why: Refusal, now: Instant) {
        let avoid = match why {
            Refusal::Full => return,
            Refusal::Paused | Refusal::Stopping => return self.unreached(id),
            Refusal::Gone => Duration::from_secs(5),
            Refusal::Failed => Duration::from_secs(30),
        };
        if let Some(s) = self.apps.get_mut(app) {
            s.avoid.retain(|(n, _)| **n != *id);
            s.avoid.push((id.into(), now + avoid));
        }
    }

    /// No requests for `id` until it says how it is again.
    pub fn unreached(&mut self, id: &str) {
        if let Some(n) = self.node(id).filter(|n| !n.here) {
            n.off = true;
        }
    }

    /// This node's requests at others, without WebSockets.
    pub fn away(&self) -> usize {
        self.nodes.iter().filter(|n| !n.here).flat_map(|n| n.ours.values()).map(|o| o.requests).sum()
    }

    /// Once a second: which nodes should start which apps now, because those
    /// that run them can't keep up. Takes nodes that aren't needed off.
    pub fn look(&mut self, most: impl Fn(&str) -> usize, runs: impl Fn(&str, &Load) -> bool, now: Instant) -> Vec<(String, Id)> {
        let mut start = Vec::new();
        let nodes = &self.nodes;
        self.apps.retain(|app, s| {
            let on: Vec<&Node> = s.nodes.iter().filter_map(|id| nodes.iter().find(|n| n.id == *id)).collect();
            let alive = on.iter().any(|n| n.app(app).is_some() || n.ours.contains_key(app));
            if !alive && now.duration_since(s.used) > FORGET {
                return false;
            }
            s.hot = if !on.is_empty() && on.iter().all(|n| n.hot(app)) { s.hot + 1 } else { 0 };
            if s.hot >= HOT_LOOKS && on.len() < most(app) {
                let avoid = |n: &&Node| s.avoid.iter().any(|(id, until)| *id == n.id && *until > now);
                let free = nodes.iter().filter(|n| {
                    n.ready(now) && n.load.as_ref().is_some_and(|l| l.cpu < CROWDED && runs(app, l)) && !s.nodes.contains(&n.id) && !avoid(n)
                });
                if let Some(n) = next(free, app) {
                    s.nodes.push(n.id.clone());
                    (s.added, s.hot, s.quiet) = (now, 0, 0);
                    start.push((app.clone(), n.id.clone()));
                }
                return true;
            }
            let Some((last, rest)) = on.split_last().filter(|(_, rest)| !rest.is_empty()) else { return true };
            if now.duration_since(s.added) < STARTS_WITHIN {
                return true;
            }
            // Stopped there for being idle, or it never started.
            let stopped = last.app(app).is_none() && !last.ours.contains_key(app);
            s.quiet = if enough(app, rest, &on) { s.quiet + 1 } else { 0 };
            if stopped || s.quiet >= QUIET_LOOKS {
                s.nodes.pop();
                s.quiet = 0;
            }
            true
        });
        start
    }

    #[cfg(test)]
    fn on(&self, app: &str) -> Vec<&str> {
        self.apps.get(app).map(|s| s.nodes.iter().map(|n| &**n).collect()).unwrap_or_default()
    }
}

/// The node an app gets next: one that still runs it, else the freest.
fn next<'a>(nodes: impl Iterator<Item = &'a Node>, app: &str) -> Option<&'a Node> {
    let all: Vec<&Node> = nodes.collect();
    let running = all.iter().copied().filter(|n| n.app(app).is_some() && n.fill(app, Kind::Request).room && !n.hot(app));
    least(running, app, Kind::Request).or_else(|| freest(all.into_iter()))
}

/// Whether `rest` could do what `all` do, and have room left.
fn enough(app: &str, rest: &[&Node], all: &[&Node]) -> bool {
    let (mut cpu, mut busy) = (0.0, 0.0);
    for n in all {
        cpu += n.app(app).map_or(0.0, |a| a.cpu);
        busy += n.fill(app, Kind::Request).first * n.app(app).map_or(1, |a| a.copies) as f64;
    }
    let (mut cores, mut places) = (0.0, 0.0);
    for a in rest.iter().filter_map(|n| n.app(app)) {
        cores += a.per_copy * a.copies_most as f64;
        places += a.places as f64 / a.copies as f64 * a.copies_most as f64;
    }
    cpu <= QUIET * cores && busy <= QUIET * places
}

#[cfg(test)]
#[path = "choose_tests.rs"]
mod tests;
