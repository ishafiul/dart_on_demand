//! Queues: an app sends messages and handles them later, in batches, with
//! retries (`[[queue]]` in its settings).
//!
//! A queue is a reserved cell, `queue.<id>`, with one key per waiting
//! message: `m/<when it may be handled, ms>/<message id>`, so the first keys
//! are the ones due. The node that owns the cell takes batches, starts the
//! app if it sleeps, and waits for its answer. So:
//!
//! - **A sent message isn't lost.** It is in the cell (in the bucket) before
//!   `send` returns, and leaves it only once it was handled, moved to the
//!   dead-letter queue, or tried too often.
//! - **At least once.** Which messages are being handled is only in the
//!   owner's memory. If it dies, the next owner finds them all waiting and
//!   hands them out again.
//! - **An attempt counts once the app took the batch.** An app that doesn't
//!   start, or has no handler, uses up no retries: the queue waits, longer
//!   each time, until it does or a new version is deployed.
//! - **Some node always looks.** While messages wait there is a wake entry in
//!   the bucket (see `alarms`), written before the first of them. It isn't
//!   exact, to save writes: the owner knows from memory what is due.

mod edit;

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use store::kv::QUEUE;
use store::queue::{cell_id, key, visible, Msg, Origin, PAUSED, SENT};
use store::settings::QueueConfig;

use super::alarms::wake_key;
use super::kv::cell::Cell;
use super::kv::log::Op;
use super::kv::{month, now_ms, KvError, MOVED};
use super::objects::{node_error, ObjReq, ObjResp, Objects, Target};
use nodelog::log::{log, Event};

/// A message's largest JSON, in bytes.
pub const MAX_MESSAGE: usize = 128 * 1024;
/// Most messages, and bytes, in one send or one batch.
pub const MAX_MESSAGES: usize = 100;
pub const MAX_BYTES: usize = 1 << 20;
/// The longest a message can be put off.
pub const MAX_DELAY: Duration = Duration::from_secs(7 * 24 * 3600);
/// A message nothing handled is dropped after this long.
pub const KEEP: Duration = Duration::from_secs(14 * 24 * 3600);

/// The answer's header when the app didn't take the batch.
pub const NOT_TAKEN: &str = "x-dod-queue-not-taken";

/// While messages wait, another node looks at the queue at the latest this
/// long after they were due.
const GUARD_MS: u64 = 60_000;
/// The first retry's delay, doubled for each one after; and the most.
const BACKOFF_MS: u64 = 4_000;
const MAX_BACKOFF_MS: u64 = 3_600_000;
/// How long a dead letter's own queue may be out of reach before the message
/// is tried once more instead.
const DEAD_RETRY_MS: u64 = 60_000;

/// `x-dod-event`s for a queue's cell.
const SEND: &str = "queue-send";
const LOOK: &str = "queue-look";
const ARM: &str = "queue-arm";
const EDIT: &str = "queue-edit";

#[derive(serde::Serialize, serde::Deserialize)]
struct New {
    body: String,
    /// Seconds before it may be handled.
    #[serde(default)]
    delay: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    from: Option<Origin>,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Sending {
    messages: Vec<New>,
    /// They were sent before, and counted then.
    #[serde(default)]
    again: bool,
}

/// What the app answers for a batch. With a 2xx, what it doesn't name is
/// done; with any other status, what it doesn't name failed.
#[derive(serde::Deserialize, Default)]
#[serde(default)]
struct Answer {
    done: Vec<String>,
    retry: Vec<Again>,
    error: Option<String>,
}

#[derive(serde::Deserialize)]
struct Again {
    id: String,
    delay: Option<f64>,
    error: Option<String>,
}

type Key = Vec<u8>;

/// One queue on this node, in memory.
#[derive(Default)]
struct Queue {
    guard: Mutex<Guard>,
    work: Mutex<Work>,
}

#[derive(Default)]
struct Guard {
    /// The cell's epoch the rest is about.
    epoch: u64,
    /// The wake entry.
    at: Option<u64>,
    /// Sends that found the entry early enough, but haven't written yet.
    sending: usize,
    /// Messages sent in a month.
    sent: Option<(String, u64)>,
    /// Nothing is handed out, so nothing needs a wake entry.
    paused: bool,
}

#[derive(Default)]
struct Work {
    /// Handed to the app, not settled yet.
    taken: HashSet<Key>,
    batches: usize,
    /// The app doesn't take batches: not before this time, and how often it
    /// didn't.
    hold: u64,
    refused: u32,
    timer: Option<(u64, tokio::task::AbortHandle)>,
}

/// Each app's queues, from its live version.
#[derive(Default)]
pub struct Queues {
    live: RwLock<HashMap<String, Arc<[QueueConfig]>>>,
    here: Mutex<HashMap<(String, String), Arc<Queue>>>,
    /// `RUNTIME_QUEUE_LIMIT`; 0: none.
    limit: AtomicU64,
}

impl Queues {
    fn of(&self, app: &str) -> Option<Arc<[QueueConfig]>> {
        self.live.read().unwrap().get(app).cloned()
    }

    fn config(&self, app: &str, id: &str) -> Option<QueueConfig> {
        self.of(app)?.iter().find(|q| cell_id(&q.name) == id).cloned()
    }

    fn here(&self, app: &str, id: &str) -> Arc<Queue> {
        self.here.lock().unwrap().entry((app.to_string(), id.to_string())).or_default().clone()
    }

    /// Messages `app` sent in `month`, to the queues this node has.
    fn sent(&self, app: &str, month: &str) -> u64 {
        let mine: Vec<Arc<Queue>> = self.here.lock().unwrap().iter().filter(|((a, _), _)| a == app).map(|(_, q)| q.clone()).collect();
        mine.iter().filter_map(|q| q.guard.lock().unwrap().sent.clone()).filter(|(m, _)| m == month).map(|(_, n)| n).sum()
    }
}

impl Guard {
    /// What it knows is about this ownership of the cell; else it starts over.
    fn at_epoch(&mut self, cell: &Cell) {
        if self.epoch != cell.epoch() {
            let sent = cell.get(SENT).ok().flatten().and_then(|e| store::queue::sent(&e.value));
            let paused = cell.get(PAUSED).ok().flatten().is_some();
            *self = Guard { epoch: cell.epoch(), at: None, sending: self.sending, sent, paused };
        }
    }
}

fn put(m: &Msg, visible: u64) -> Op {
    let until = m.sent.max(visible) + KEEP.as_millis() as u64;
    Op::Put(key(visible, &m.id), until, serde_json::to_vec(m).unwrap_or_default())
}

fn target(id: &str) -> Target {
    Target { binding: QUEUE.into(), id: id.into(), name: None }
}

fn event(name: &str, body: Vec<u8>) -> ObjReq {
    let trusted = vec![("x-dod-event".to_string(), name.to_string())];
    ObjReq { method: "POST".into(), path: "/".into(), headers: vec![], body: body.into(), trusted }
}

fn delay_ms(seconds: f64) -> Result<u64, KvError> {
    if !(0.0..=MAX_DELAY.as_secs_f64()).contains(&seconds) {
        return Err(KvError::bad(format!("a delay is 0 to {} seconds, got {seconds}", MAX_DELAY.as_secs())));
    }
    Ok((seconds * 1000.0) as u64)
}

fn backoff(tries: u32) -> u64 {
    (BACKOFF_MS << tries.min(16)).min(MAX_BACKOFF_MS)
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, KvError> + Send + 'static) -> Result<T, KvError> {
    tokio::task::spawn_blocking(f).await.unwrap_or_else(|e| Err(KvError::internal(e.to_string())))
}

/// The messages to hand out now.
#[derive(Default)]
struct Due {
    batch: Vec<(Key, Msg)>,
    /// No more fits, so there is nothing to wait for.
    full: bool,
    /// When the first message after them is due.
    next: Option<u64>,
}

fn due(cell: &Cell, taken: &HashSet<Key>, max: usize, now: u64) -> Result<Due, KvError> {
    let (mut d, mut bytes) = (Due::default(), 0);
    cell.scan(b"m/", |k, v| {
        if taken.contains(k) {
            return true;
        }
        match visible(k) {
            Some(at) if at > now => {
                d.next = Some(at);
                return false;
            }
            Some(_) => {}
            None => return true,
        }
        let Ok(m) = serde_json::from_slice::<Msg>(v) else { return true };
        if d.batch.len() == max || (!d.batch.is_empty() && bytes + m.body.len() > MAX_BYTES) {
            d.full = true;
            return false;
        }
        bytes += m.body.len();
        d.batch.push((k.to_vec(), m));
        true
    })?;
    d.full |= d.batch.len() == max;
    Ok(d)
}

/// How a batch ended.
enum Ended {
    Answered(u16, Answer),
    /// The app never had it.
    NotTaken(String),
    /// It had it, and didn't say how it went.
    Lost(String),
    /// This node is stopping or paused: another one hands it out again.
    LeftOver,
}

impl Objects {
    /// Messages `app` sent this month (UTC) to the queues this node has.
    pub fn queue_sent(&self, app: &str) -> u64 {
        self.queues.sent(app, &month(now_ms()))
    }

    /// The most messages an app may send in a calendar month; None: no limit.
    pub fn set_queue_limit(&self, limit: Option<u64>) {
        self.queues.limit.store(limit.unwrap_or(0), Ordering::Relaxed);
    }

    /// `app`'s live version has these queues. An error means some may not be
    /// looked at: call it again.
    pub async fn set_queues(self: &Arc<Self>, app: &str, queues: Vec<QueueConfig>) -> Result<(), String> {
        let names: Vec<String> = queues.iter().map(|q| q.name.clone()).collect();
        self.queues.live.write().unwrap().insert(app.to_string(), queues.into());
        for name in names {
            let r = self.call(app, &target(&cell_id(&name)), event(ARM, vec![]), false).await;
            if !(200..300).contains(&r.status) {
                return Err(format!("queue {name}: not ready yet: {}", String::from_utf8_lossy(&r.body)));
            }
        }
        Ok(())
    }

    /// `app` was removed.
    pub fn forget_queues(&self, app: &str) {
        self.queues.live.write().unwrap().remove(app);
        self.queues.here.lock().unwrap().retain(|(a, _), q| {
            if a == app {
                if let Some((_, t)) = q.work.lock().unwrap().timer.take() {
                    t.abort();
                }
            }
            a != app
        });
    }

    /// `app` sends messages: `{"messages": [{"body": "<JSON>", "delay": s}]}`.
    /// Answers with their ids once they are saved.
    pub(crate) async fn send_queue(self: &Arc<Self>, app: &str, name: &str, body: &[u8]) -> ObjResp {
        let checked = || -> Result<Vec<u8>, KvError> {
            let mut s: Sending = serde_json::from_slice(body).map_err(|e| KvError::bad(format!("bad messages: {e}")))?;
            if s.messages.is_empty() || s.messages.len() > MAX_MESSAGES {
                return Err(KvError::bad(format!("send 1 to {MAX_MESSAGES} messages at a time, got {}", s.messages.len())));
            }
            s.again = false;
            for m in &mut s.messages {
                m.from = None; // the node's to say, as is `again`
                delay_ms(m.delay)?;
                if m.body.len() > MAX_MESSAGE {
                    return Err(KvError { status: 413, msg: format!("a message is {} bytes, over the {MAX_MESSAGE} byte limit", m.body.len()) });
                }
            }
            if s.messages.iter().map(|m| m.body.len()).sum::<usize>() > MAX_BYTES {
                return Err(KvError { status: 413, msg: format!("these messages are over {MAX_BYTES} bytes together: send fewer at a time") });
            }
            Ok(serde_json::to_vec(&s).unwrap_or_default())
        };
        match checked() {
            Ok(b) => self.call(app, &target(&cell_id(name)), event(SEND, b), false).await,
            Err(e) => node_error(e.status, e.msg),
        }
    }

    /// Changes the queue with this cell `id` from outside the app.
    pub(crate) async fn change_queue(self: &Arc<Self>, app: &str, id: &str, edit: &store::work::QueueEdit) -> ObjResp {
        let r = self.call(app, &target(id), event(EDIT, serde_json::to_vec(edit).unwrap_or_default()), false).await;
        match r.status {
            // An older node took it for a look.
            204 => node_error(store::work::UNKNOWN, "the node that has this queue doesn't know how to do that: update it"),
            _ => r,
        }
    }

    /// A queue's wake entry for `at` came up: asks the owner (maybe this
    /// node) to look.
    pub(crate) async fn fire_queue(self: &Arc<Self>, app: &str, id: &str, at: u64) {
        // As with cron jobs: the entry stays listed for nodes that can.
        if self.queues.of(app).is_none() || !self.ready() {
            return;
        }
        let r = self.call(app, &target(id), event(LOOK, at.to_string().into_bytes()), false).await;
        if !(200..300).contains(&r.status) {
            // The entry is listed again within a minute.
            log(Event::Warn, app, format!("queue: messages wait, but their node can't be asked yet: {} {}", r.status, String::from_utf8_lossy(&r.body)));
        }
    }

    /// On the owner. Answers at once: batches go on after it.
    pub(crate) async fn queue_here(self: &Arc<Self>, app: &str, t: &Target, event: &str, body: &[u8]) -> ObjResp {
        let Some(cell) = self.kv.open_cell(app, &t.cell()) else { return node_error(503, "the queue moved; try again") };
        let (me, a, id) = (self.clone(), app.to_string(), t.id.clone());
        if event == SEND {
            // Also on a node that is stopping: its app still sends.
            let Ok(s) = serde_json::from_slice::<Sending>(body) else { return node_error(400, "bad messages") };
            let sent = blocking(move || {
                let ids = me.save_messages(&a, &id, &cell, s.messages, s.again)?;
                me.look(&a, &id);
                Ok(ids)
            });
            return match sent.await {
                Ok(ids) => ObjResp {
                    status: 200,
                    headers: vec![("content-type".into(), "application/json".into())],
                    body: serde_json::json!({ "ids": ids }).to_string().into(),
                },
                Err(e) => node_error(e.status, e.msg),
            };
        }
        if event == EDIT {
            let Ok(edit) = serde_json::from_slice(body) else { return node_error(store::work::UNKNOWN, "the node that has this queue doesn't know how to do that: update it") };
            return self.clone().edit_queue(a, id, cell, edit).await;
        }
        if !self.ready() {
            if self.queues.here(app, &t.id).work.lock().unwrap().batches > 0 {
                return ObjResp::empty(204);
            }
            // Paused: let a node that starts apps have it.
            drop(cell);
            let (kv, c) = (self.kv.clone(), t.cell());
            let _ = tokio::task::spawn_blocking(move || kv.let_go(&a, &c)).await;
            return node_error(MOVED, "this node starts no apps now");
        }
        let fired = std::str::from_utf8(body).ok().and_then(|b| b.parse::<u64>().ok()).filter(|at| *at > 0);
        let arm = event == ARM;
        if arm {
            // A deploy may have brought the handler, or the fix.
            let q = self.queues.here(app, &t.id);
            let mut w = q.work.lock().unwrap();
            (w.hold, w.refused) = (0, 0);
        }
        match blocking(move || {
            me.keep_guard(&a, &id, &cell, fired, arm)?;
            me.look(&a, &id);
            Ok(())
        })
        .await
        {
            Ok(()) => ObjResp::empty(204),
            Err(e) => node_error(e.status, e.msg),
        }
    }

    /// Makes sure a wake entry comes up by `by`, before a message that needs
    /// it is written.
    fn guard_by(&self, app: &str, id: &str, g: &mut Guard, by: u64) -> Result<(), KvError> {
        if g.paused || g.at.is_some_and(|at| at <= by) {
            return Ok(());
        }
        let store = self.kv.store();
        store.put(&wake_key(app, QUEUE, id, by), b"").map_err(KvError::unavailable)?;
        self.alarms.add(app, QUEUE, id, by);
        if let Some(old) = g.at.replace(by) {
            let _ = store.delete(&wake_key(app, QUEUE, id, old));
        }
        Ok(())
    }

    /// The wake entry came up (`fired`: its time), or may be missing: sets
    /// the next one if messages wait. `check`: also if there is one, which
    /// may be later than it need be.
    fn keep_guard(&self, app: &str, id: &str, cell: &Cell, fired: Option<u64>, check: bool) -> Result<(), KvError> {
        let q = self.queues.here(app, id);
        let hold = q.work.lock().unwrap().hold;
        let now = now_ms();
        let mut g = q.guard.lock().unwrap();
        g.at_epoch(cell);
        let over = g.at.is_none_or(|at| at <= now);
        if over || check {
            let mut first = (g.sending > 0).then_some(now);
            cell.scan(b"m/", |k, _| {
                first = first.into_iter().chain(visible(k)).min();
                false
            })?;
            let old = if over { g.at.take() } else { None };
            // Not in the app's settings now: the messages wait for a version
            // that has it, which looks here first.
            if let Some(first) = first.filter(|_| self.queues.config(app, id).is_some()) {
                self.guard_by(app, id, &mut g, first.max(now + GUARD_MS).max(hold))?;
            }
            if let Some(old) = old.filter(|old| Some(*old) != fired) {
                let _ = self.kv.store().delete(&wake_key(app, QUEUE, id, old));
            }
        }
        if let Some(at) = fired.filter(|at| Some(*at) != g.at) {
            let _ = self.kv.store().delete(&wake_key(app, QUEUE, id, at));
        }
        Ok(())
    }

    fn save_messages(&self, app: &str, id: &str, cell: &Cell, new: Vec<New>, again: bool) -> Result<Vec<String>, KvError> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let (now, n) = (now_ms(), new.len() as u64);
        let mut ops = Vec::with_capacity(new.len() + 1);
        let mut ids = Vec::with_capacity(new.len());
        let mut first = u64::MAX;
        // Dead letters were counted when they were sent.
        let counts = !again && new.iter().all(|m| m.from.is_none());
        for m in new {
            let at = now + delay_ms(m.delay)?;
            // In the order they were sent, and never the same twice: only one
            // node owns the cell in an epoch.
            let id = format!("{now:012x}{:06x}{:08x}", cell.epoch(), NEXT.fetch_add(1, Ordering::Relaxed) as u32);
            ops.push(put(&Msg { id: id.clone(), sent: now, tries: 0, body: m.body, from: m.from }, at));
            ids.push(id);
            first = first.min(at);
        }
        let q = self.queues.here(app, id);
        let this = month(now);
        q.guard.lock().unwrap().at_epoch(cell);
        let limit = self.queues.limit.load(Ordering::Relaxed);
        if counts && limit > 0 && self.queues.sent(app, &this) + n > limit {
            return Err(KvError::limited(format!("{app} has sent its {limit} queue messages for {this} (UTC). Sending works again next month; messages already sent are still handled.")));
        }
        {
            let mut g = q.guard.lock().unwrap();
            self.guard_by(app, id, &mut g, first.max(now + GUARD_MS))?;
            g.sending += 1;
            if counts {
                let sent = g.sent.take().filter(|(m, _)| *m == this).map_or(0, |(_, n)| n) + n;
                ops.push(Op::Put(SENT.to_vec(), 0, serde_json::to_vec(&(&this, sent)).unwrap_or_default()));
                g.sent = Some((this, sent));
            }
        }
        // A dead letter leaves another queue as it comes here: always taken.
        let wrote = if counts { self.kv.store_in(app, cell, ops) } else { cell.write_all(ops) };
        q.guard.lock().unwrap().sending -= 1;
        wrote.map(|_| ids)
    }

    /// Hands out what is due, as far as the queue's settings allow, and sets
    /// a timer for what is due next. Blocking; call it whenever that may have
    /// changed.
    fn look(self: &Arc<Self>, app: &str, id: &str) {
        let (Some(cfg), true) = (self.queues.config(app, id), self.ready()) else { return };
        let Some(cell) = self.kv.open_cell(app, &target(id).cell()) else { return };
        let q = self.queues.here(app, id);
        {
            let mut g = q.guard.lock().unwrap();
            g.at_epoch(&cell);
            if g.paused {
                return;
            }
        }
        let mut w = q.work.lock().unwrap();
        while w.batches < cfg.max_concurrency {
            let now = now_ms();
            if w.hold > now {
                let at = w.hold;
                return self.look_later(app, id, &mut w, at);
            }
            let d = match due(&cell, &w.taken, cfg.max_batch, now) {
                Ok(d) => d,
                Err(_) => return, // moved, or its lease is out: the wake entry brings it back
            };
            // The oldest message says when a batch goes out as it is.
            let ready = d.batch.first().and_then(|(k, _)| visible(k)).map(|at| at + cfg.max_wait.as_millis() as u64);
            match ready {
                Some(at) if d.full || at <= now => {}
                wait => {
                    if let Some(at) = wait.into_iter().chain(d.next).min() {
                        self.look_later(app, id, &mut w, at);
                    }
                    return;
                }
            }
            w.batches += 1;
            w.taken.extend(d.batch.iter().map(|(k, _)| k.clone()));
            cell.pin();
            let (me, a, i, c, cfg) = (self.clone(), app.to_string(), id.to_string(), cell.clone(), cfg.clone());
            tokio::runtime::Handle::current().spawn(async move { me.run_batch(a, i, cfg, c, d.batch).await });
        }
    }

    /// One timer per queue, for the earliest time asked for.
    fn look_later(self: &Arc<Self>, app: &str, id: &str, w: &mut Work, at: u64) {
        if let Some((set, t)) = &w.timer {
            if *set <= at && !t.is_finished() {
                return;
            }
            t.abort();
        }
        let (me, a, i) = (self.clone(), app.to_string(), id.to_string());
        let task = tokio::runtime::Handle::current().spawn(async move {
            tokio::time::sleep(Duration::from_millis(at.saturating_sub(now_ms()))).await;
            // Its own task, so a new timer doesn't stop it halfway.
            tokio::spawn(async move { me.fire_queue(&a, &i, 0).await });
        });
        w.timer = Some((at, task.abort_handle()));
    }

    async fn run_batch(self: Arc<Self>, app: String, id: String, cfg: QueueConfig, cell: Arc<Cell>, batch: Vec<(Key, Msg)>) {
        let (label, started) = (format!("queue {}", cfg.name), now_ms());
        let ended = self.deliver_batch(&app, &cfg, &batch).await;
        let keys: Vec<Key> = batch.iter().map(|(k, _)| k.clone()).collect();
        let mut left = false;
        let mut hold = None;
        match ended {
            Ended::LeftOver => {
                log(Event::Info, &app, format!("{label}: {} message(s) left for another node, this one is stopping or paused", batch.len()));
                left = true;
            }
            Ended::NotTaken(why) => hold = Some(why),
            Ended::Answered(status, answer) => {
                let ok = (200..300).contains(&status);
                let error = answer.error.clone().unwrap_or_else(|| format!("the app answered {status}"));
                self.settle(&app, &id, &cfg, &cell, batch, answer, ok, &error, started).await;
            }
            Ended::Lost(why) => self.settle(&app, &id, &cfg, &cell, batch, Answer::default(), false, &why, started).await,
        }
        let free = {
            let q = self.queues.here(&app, &id);
            let mut w = q.work.lock().unwrap();
            w.batches -= 1;
            for k in &keys {
                w.taken.remove(k);
            }
            match &hold {
                Some(why) => {
                    // Batches that ran side by side count once.
                    if w.hold <= now_ms() {
                        let wait = backoff(w.refused);
                        w.refused += 1;
                        w.hold = now_ms() + wait;
                        log(Event::Warn, &app, format!("{label}: messages wait: {why}; trying again in {}s", wait / 1000));
                    }
                }
                None => (w.hold, w.refused) = (0, 0),
            }
            w.batches == 0
        };
        cell.unpin();
        drop(cell);
        let (me, c) = (self.clone(), target(&id).cell());
        let _ = tokio::task::spawn_blocking(move || match left {
            true if free => me.kv.let_go(&app, &c),
            true => {}
            false => me.look(&app, &id),
        })
        .await;
    }

    async fn deliver_batch(&self, app: &str, cfg: &QueueConfig, batch: &[(Key, Msg)]) -> Ended {
        let Some(d) = self.deliverer() else { return Ended::LeftOver };
        let messages: Vec<serde_json::Value> = batch
            .iter()
            .map(|(_, m)| serde_json::json!({ "id": m.id, "sent": m.sent, "attempt": m.tries + 1, "body": m.body, "from": m.from }))
            .collect();
        let req = ObjReq {
            method: "POST".into(),
            path: "/".into(),
            headers: vec![
                ("content-type".into(), "application/json".into()),
                ("x-dod-event".into(), "queue".into()),
                ("x-dod-queue".into(), cfg.name.clone()),
            ],
            body: serde_json::json!({ "messages": messages }).to_string().into(),
            trusted: vec![],
        };
        let ended = match tokio::time::timeout(cfg.timeout, d.deliver(app.to_string(), req)).await {
            Err(_) => Ended::Lost(format!("still running after its timeout of {}s", cfg.timeout.as_secs())),
            Ok(Err(e)) => Ended::Lost(e),
            Ok(Ok(r)) => {
                let text = String::from_utf8_lossy(&r.body).into_owned();
                match serde_json::from_str::<Answer>(&text) {
                    _ if r.header(NOT_TAKEN).is_some() => Ended::NotTaken(text),
                    Ok(a) => Ended::Answered(r.status, a),
                    Err(_) if r.body.is_empty() => Ended::Answered(r.status, Answer::default()),
                    Err(e) => Ended::Lost(format!("the app's answer can't be read: {e}")),
                }
            }
        };
        match ended {
            Ended::Lost(_) | Ended::NotTaken(_) if !self.ready() => Ended::LeftOver,
            e => e,
        }
    }

    /// Takes handled messages out, puts failed ones back for later, and moves
    /// those that failed too often to the dead-letter queue.
    #[allow(clippy::too_many_arguments)]
    async fn settle(self: &Arc<Self>, app: &str, id: &str, cfg: &QueueConfig, cell: &Arc<Cell>, batch: Vec<(Key, Msg)>, answer: Answer, ok: bool, error: &str, started: u64) {
        let label = format!("queue {}", cfg.name);
        let done: HashSet<&str> = answer.done.iter().map(|d| d.as_str()).collect();
        let retry: HashMap<&str, &Again> = answer.retry.iter().map(|a| (a.id.as_str(), a)).collect();
        let (now, total) = (now_ms(), batch.len());
        let (mut ops, mut dead, mut soonest, mut again) = (Vec::new(), Vec::new(), u64::MAX, 0);
        let mut why = None;
        for (k, mut m) in batch {
            let asked = retry.get(m.id.as_str());
            if done.contains(m.id.as_str()) || (ok && asked.is_none()) {
                ops.push(Op::Delete(k));
                continue;
            }
            let error = asked.and_then(|a| a.error.as_deref()).unwrap_or(if ok { "the app asked for a retry" } else { error });
            let error: String = error.chars().take(300).collect();
            why.get_or_insert_with(|| error.clone());
            if m.tries >= cfg.max_retries {
                dead.push((k, m, error));
                continue;
            }
            let wait = asked.and_then(|a| a.delay).and_then(|d| delay_ms(d).ok());
            let wait = wait.or(cfg.retry_delay.map(|d| d.as_millis() as u64)).unwrap_or_else(|| backoff(m.tries));
            m.tries += 1;
            again += 1;
            soonest = soonest.min(now + wait);
            ops.push(put(&m, now + wait));
            ops.push(Op::Delete(k));
        }
        let handled = total - again - dead.len();
        let gave_up = dead.len();
        // Into the other queue before out of this one.
        for (k, m, error) in dead {
            if let Some(to) = &cfg.dead_letter {
                let from = Some(Origin { queue: cfg.name.clone(), id: m.id.clone(), error });
                let s = Sending { again: false, messages: vec![New { body: m.body.clone(), delay: 0.0, from }] };
                let r = self.call(app, &target(&cell_id(to)), event(SEND, serde_json::to_vec(&s).unwrap_or_default()), false).await;
                if !(200..300).contains(&r.status) {
                    log(Event::Warn, app, format!("{label}: a message can't be moved to {to} yet: {}", String::from_utf8_lossy(&r.body)));
                    soonest = soonest.min(now + DEAD_RETRY_MS);
                    ops.push(put(&m, now + DEAD_RETRY_MS));
                }
            }
            ops.push(Op::Delete(k));
        }
        if let Some(why) = why {
            let mut parts = Vec::new();
            if again > 0 {
                parts.push(format!("{again} will be tried again"));
            }
            if gave_up > 0 {
                let to = cfg.dead_letter.as_ref().map_or("dropped".to_string(), |d| format!("moved to {d}"));
                parts.push(format!("{gave_up} failed {} time(s), {to}", cfg.max_retries + 1));
            }
            log(Event::Warn, app, format!("{label}: {} of {total} message(s) failed: {why}; {}", again + gave_up, parts.join(", ")));
        } else {
            log(Event::Info, app, format!("{label}: {handled} message(s) handled in {:.1}s", (now_ms() - started) as f64 / 1000.0));
        }
        // Not saved means handled again: worth a few tries.
        for left in (0..5).rev() {
            let (me, a, i, c, o) = (self.clone(), app.to_string(), id.to_string(), cell.clone(), ops.clone());
            let saved = blocking(move || {
                if soonest != u64::MAX {
                    let q = me.queues.here(&a, &i);
                    let mut g = q.guard.lock().unwrap();
                    g.at_epoch(&c);
                    me.guard_by(&a, &i, &mut g, soonest.max(now_ms() + GUARD_MS))?;
                }
                c.write_all(o)
            })
            .await;
            match saved {
                Ok(()) => return,
                Err(e) if left == 0 || cell.is_closed() => {
                    return log(Event::Warn, app, format!("{label}: what became of {total} message(s) wasn't saved, so they will be handled again: {}", e.msg))
                }
                Err(_) => tokio::time::sleep(Duration::from_secs(1)).await,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;

    use store::blob::{BlobStore, FsStore};
    use store::settings::{parse_settings, Limits};
    use store::work::{QueueEdit, Which};

    use super::super::alarms::PREFIX;
    use super::super::kv::{Durability, Kv, KvConfig};
    use super::super::objects::{Deliver, Delivered};
    use super::*;

    type Seen = Vec<(String, u32)>;
    type Handler = Box<dyn Fn(&str, &Seen) -> Result<ObjResp, String> + Send + Sync>;

    /// A fake app: notes each batch's messages (body, attempt).
    struct App {
        batches: Mutex<Vec<(String, Seen)>>,
        answer: Mutex<Handler>,
        ready: AtomicBool,
        slow: AtomicU64,
    }

    impl App {
        fn new() -> Arc<App> {
            Arc::new(App { batches: Mutex::default(), answer: Mutex::new(Box::new(|_, _| Ok(ObjResp::empty(204)))), ready: AtomicBool::new(true), slow: AtomicU64::new(0) })
        }

        fn answers(&self, f: impl Fn(&str, &Seen) -> Result<ObjResp, String> + Send + Sync + 'static) {
            *self.answer.lock().unwrap() = Box::new(f);
        }

        fn batches(&self, queue: &str) -> Vec<Seen> {
            self.batches.lock().unwrap().iter().filter(|(q, _)| q == queue).map(|(_, b)| b.clone()).collect()
        }

        /// Waits until it had `n` messages from `queue`.
        async fn had(&self, queue: &str, n: usize) -> Seen {
            for _ in 0..1000 {
                let all: Seen = self.batches(queue).concat();
                if all.len() >= n {
                    assert_eq!(all.len(), n, "{all:?}");
                    return all;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            panic!("only had {:?}", self.batches(queue));
        }
    }

    struct To(Arc<App>);

    impl Deliver for To {
        fn deliver(&self, _app: String, req: ObjReq) -> Delivered {
            let app = self.0.clone();
            let queue = req.headers.iter().find(|(h, _)| h == "x-dod-queue").unwrap().1.clone();
            let v: serde_json::Value = serde_json::from_slice(&req.body).unwrap();
            let seen: Seen = v["messages"].as_array().unwrap().iter().map(|m| (m["body"].as_str().unwrap().into(), m["attempt"].as_u64().unwrap() as u32)).collect();
            let ids: Vec<String> = v["messages"].as_array().unwrap().iter().map(|m| m["id"].as_str().unwrap().into()).collect();
            Box::pin(async move {
                app.batches.lock().unwrap().push((queue.clone(), seen.clone()));
                tokio::time::sleep(Duration::from_millis(app.slow.load(Ordering::SeqCst))).await;
                let r = (app.answer.lock().unwrap())(&queue, &seen);
                // "$0" in an answer is the first message's id, and so on.
                r.map(|mut r| {
                    let mut text = String::from_utf8_lossy(&r.body).into_owned();
                    for (i, id) in ids.iter().enumerate() {
                        text = text.replace(&format!("${i}"), id);
                    }
                    r.body = text.into();
                    r
                })
            })
        }

        fn ready(&self) -> bool {
            self.0.ready.load(Ordering::SeqCst)
        }
    }

    fn answer(status: u16, body: &'static str) -> Result<ObjResp, String> {
        Ok(ObjResp { status, headers: vec![], body: body.into() })
    }

    struct Bed {
        dir: std::path::PathBuf,
        store: Arc<dyn BlobStore>,
    }

    impl Bed {
        fn new(tag: &str) -> Bed {
            let dir = std::env::temp_dir().join(format!("queue-test-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let store = Arc::new(FsStore::open(&dir.join("bucket")).unwrap());
            Bed { dir, store }
        }

        async fn node(&self, id: &'static str, app: &Arc<App>, settings: &str) -> Arc<Objects> {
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
            o.set_queues("shop", queues(settings)).await.unwrap();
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

    fn queues(settings: &str) -> Vec<QueueConfig> {
        parse_settings(settings, &Limits::default()).unwrap().queue
    }

    fn id() -> String {
        cell_id("jobs")
    }

    async fn send(o: &Arc<Objects>, bodies: &[&str], delay: f64) -> u16 {
        let m: Vec<_> = bodies.iter().map(|b| serde_json::json!({ "body": b, "delay": delay })).collect();
        let r = o.send_queue("shop", "jobs", serde_json::json!({ "messages": m }).to_string().as_bytes()).await;
        r.status
    }

    /// Messages in the cell, once nothing is being handled.
    async fn waiting(o: &Arc<Objects>, queue: &str) -> usize {
        let id = cell_id(queue);
        let q = o.queues.here("shop", &id);
        for _ in 0..1000 {
            if q.work.lock().unwrap().batches == 0 {
                let mut n = 0;
                o.kv.open_cell("shop", &target(&id).cell()).unwrap().scan(b"m/", |_, _| { n += 1; true }).unwrap();
                return n;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("still busy");
    }

    const JOBS: &str = "[[queue]]\nname = \"jobs\"\n";

    #[tokio::test(flavor = "multi_thread")]
    async fn hands_messages_out_once_in_batches() {
        let (bed, app) = (Bed::new("once"), App::new());
        let a = bed.node("a", &app, JOBS).await;
        let b = bed.node("b", &app, JOBS).await;
        app.slow.store(150, Ordering::SeqCst);
        assert_eq!(bed.wakes(), 0, "an empty queue wakes nobody");
        assert_eq!(send(&b, &["0"], 0.0).await, 200);
        let more: Vec<String> = (1..=15).map(|n| n.to_string()).collect();
        for m in &more {
            assert_eq!(send(if m.len() == 1 { &a } else { &b }, &[m], 0.0).await, 200);
        }
        assert_eq!(bed.wakes(), 1);
        let mut all: Vec<u32> = app.had("jobs", 16).await.iter().map(|(b, n)| { assert_eq!(*n, 1); b.parse().unwrap() }).collect();
        // Those that came while the first was handled went out together.
        assert!(app.batches("jobs").len() < 8 && app.batches("jobs").iter().all(|b| b.len() <= 10), "{:?}", app.batches("jobs"));
        all.sort();
        assert_eq!(all, (0..16).collect::<Vec<u32>>());
        assert_eq!(waiting(&a, "jobs").await, 0);
        assert_eq!(a.kv.known_writes("shop", &month(now_ms()), true), 0, "not kv writes");
        assert_eq!(send(&a, &[], 0.0).await, 400);
        assert_eq!(send(&a, &["1"], -1.0).await, 400);
        assert_eq!(send(&a, &[&"x".repeat(MAX_MESSAGE + 1)], 0.0).await, 413);

        // The entry comes up with nothing left: it goes.
        let at = a.queues.here("shop", &id()).guard.lock().unwrap().at.unwrap();
        a.queues.here("shop", &id()).guard.lock().unwrap().at = Some(at - GUARD_MS - 1000);
        a.fire_queue("shop", &id(), at).await;
        assert_eq!(bed.wakes(), 0);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn retries_then_moves_to_the_dead_letter_queue() {
        let (bed, app) = (Bed::new("dead"), App::new());
        let settings = "[[queue]]\nname = \"jobs\"\nmax_retries = 2\nretry_delay = 0\ndead_letter = \"failed\"\nmax_wait = 0.3\n[[queue]]\nname = \"failed\"\n";
        let a = bed.node("a", &app, settings).await;
        a.set_queue_limit(Some(2));
        app.answers(|q, seen| match (q, seen.iter().position(|(b, _)| b == "bad")) {
            ("jobs", Some(0)) => answer(200, r#"{"retry": [{"id": "$0", "error": "no such user"}]}"#),
            ("jobs", Some(_)) => answer(500, r#"{"error": "boom", "done": ["$0"]}"#),
            _ => answer(204, ""),
        });
        // One batch, which fails; `good` was done before.
        assert_eq!(send(&a, &["good", "bad"], 0.0).await, 200);
        assert_eq!(app.had("jobs", 4).await, [("good".into(), 1), ("bad".into(), 1), ("bad".into(), 2), ("bad".into(), 3)]);
        assert_eq!(app.had("failed", 1).await, [("bad".into(), 1)]);
        assert_eq!((waiting(&a, "jobs").await, waiting(&a, "failed").await), (0, 0));
        // Neither retries nor dead letters count as sent, a third message does.
        assert_eq!(send(&a, &["more"], 0.0).await, 429);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn waits_for_delays_and_fuller_batches() {
        let (bed, app) = (Bed::new("waits"), App::new());
        let a = bed.node("a", &app, "[[queue]]\nname = \"jobs\"\nmax_batch = 3\nmax_wait = 30\n").await;
        send(&a, &["1"], 0.0).await;
        send(&a, &["2"], 0.0).await;
        send(&a, &["later"], 0.6).await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(app.batches("jobs").is_empty());
        assert_eq!(app.had("jobs", 3).await.len(), 3);
        assert_eq!(app.batches("jobs").len(), 1, "full, so it doesn't wait");
        // Far off: its wake entry is at its own time.
        assert_eq!(waiting(&a, "jobs").await, 0);
        a.queues.here("shop", &id()).guard.lock().unwrap().at = None;
        send(&a, &["tomorrow"], 86_400.0).await;
        let at = a.queues.here("shop", &id()).guard.lock().unwrap().at.unwrap();
        assert!(at > now_ms() + 86_000_000);
        // One that comes sooner moves it.
        send(&a, &["now"], 0.0).await;
        assert!(a.queues.here("shop", &id()).guard.lock().unwrap().at.unwrap() <= now_ms() + GUARD_MS);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_app_that_takes_nothing_uses_up_no_retries() {
        let (bed, app) = (Bed::new("refused"), App::new());
        let settings = "[[queue]]\nname = \"jobs\"\nmax_retries = 0\n";
        let a = bed.node("a", &app, settings).await;
        app.answers(|_, _| Ok(ObjResp { status: 503, headers: vec![(NOT_TAKEN.into(), "1".into())], body: "didn't start".into() }));
        send(&a, &["x"], 0.0).await;
        app.had("jobs", 1).await;
        assert_eq!(waiting(&a, "jobs").await, 1);
        a.fire_queue("shop", &id(), 0).await;
        assert_eq!(app.batches("jobs").len(), 1, "not again at once");
        // A deploy fixes it.
        app.answers(|_, _| answer(204, ""));
        a.set_queues("shop", queues(settings)).await.unwrap();
        assert_eq!(app.had("jobs", 2).await[1], ("x".into(), 1));
        assert_eq!(waiting(&a, "jobs").await, 0);

        // It took this one and crashed: that counts.
        app.answers(|_, _| Err("shop didn't answer: connection closed".into()));
        send(&a, &["y"], 0.0).await;
        app.had("jobs", 3).await;
        assert_eq!(waiting(&a, "jobs").await, 0, "dropped: no retries, no dead-letter queue");
    }

    async fn edit(o: &Arc<Objects>, queue: &str, e: QueueEdit) -> (u16, serde_json::Value) {
        let r = o.change_queue("shop", &cell_id(queue), &e).await;
        (r.status, serde_json::from_slice(&r.body).unwrap_or_default())
    }

    fn all() -> Which {
        Which { ids: vec![], sent_until: Some(now_ms()) }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_paused_queue_keeps_its_messages() {
        let (bed, app) = (Bed::new("pause"), App::new());
        let a = bed.node("a", &app, JOBS).await;
        let b = bed.node("b", &app, JOBS).await;
        let changed = |n: usize| (200, serde_json::json!({ "changed": n, "more": false }));
        send(&a, &["later"], 0.5).await;
        assert_eq!(bed.wakes(), 1);
        assert_eq!(edit(&b, "jobs", QueueEdit::Pause).await, changed(1), "on the owner");
        assert_eq!(edit(&b, "jobs", QueueEdit::Pause).await, changed(0));
        assert_eq!(bed.wakes(), 0, "nothing to wake for");
        assert_eq!(send(&b, &["1", "2"], 0.0).await, 200);
        // A deploy doesn't resume it, nor does another node that takes it.
        a.set_queues("shop", queues(JOBS)).await.unwrap();
        let (kv, c) = (a.kv.clone(), target(&id()).cell());
        tokio::task::spawn_blocking(move || kv.let_go("shop", &c)).await.unwrap();
        b.set_queues("shop", queues(JOBS)).await.unwrap();
        tokio::time::sleep(Duration::from_millis(700)).await;
        assert!(app.batches("jobs").is_empty() && bed.wakes() == 0);
        assert_eq!(edit(&a, "jobs", QueueEdit::Resume).await, changed(1));
        assert_eq!(app.had("jobs", 3).await.len(), 3);
        assert_eq!(bed.wakes(), 1);
        assert_eq!(waiting(&a, "jobs").await, 0);
    }

    async fn wait_for(o: &Arc<Objects>, queue: &str, n: usize) {
        for _ in 0..500 {
            if waiting(o, queue).await == n {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("{queue} never had {n}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn dead_letters_go_back_and_messages_are_deleted() {
        let (bed, app) = (Bed::new("edit"), App::new());
        let settings = "[[queue]]\nname = \"jobs\"\nmax_retries = 0\ndead_letter = \"failed\"\n[[queue]]\nname = \"failed\"\n";
        let a = bed.node("a", &app, settings).await;
        a.set_queue_limit(Some(3));
        // Nothing handles the dead letters.
        app.answers(|q, _| match q {
            "jobs" => answer(500, "{}"),
            _ => Ok(ObjResp { status: 503, headers: vec![(NOT_TAKEN.into(), "1".into())], body: "no handler".into() }),
        });
        send(&a, &["1", "2", "3"], 0.0).await;
        app.had("jobs", 3).await;
        wait_for(&a, "failed", 3).await;
        assert_eq!(waiting(&a, "jobs").await, 0);
        edit(&a, "failed", QueueEdit::Pause).await;
        assert_eq!(edit(&a, "failed", QueueEdit::Retry(Which { ids: vec!["nope".into()], sent_until: None })).await.1["changed"], 0);

        // Fixed: they go back, though the month's messages are used up.
        app.answers(|_, _| answer(204, ""));
        let first = now_ms();
        assert_eq!(edit(&a, "failed", all_dead_now()).await, (200, serde_json::json!({ "changed": 3, "more": false })));
        let again = app.had("jobs", 6).await;
        assert!(again[3..].iter().all(|(_, attempt)| *attempt == 1), "{again:?}");
        assert_eq!((waiting(&a, "failed").await, waiting(&a, "jobs").await), (0, 0));
        a.queues.here("shop", &cell_id("failed")).work.lock().unwrap().hold = 0;

        // What is being handled is left alone; the rest goes.
        a.set_queue_limit(None);
        app.slow.store(400, Ordering::SeqCst);
        send(&a, &["busy"], 0.0).await;
        app.had("jobs", 7).await;
        send(&a, &["later"], 60.0).await;
        assert_eq!(edit(&a, "jobs", QueueEdit::Delete(Which { ids: vec![], sent_until: Some(first - 60_000) })).await.1["changed"], 0, "only those sent before");
        assert_eq!(edit(&a, "jobs", QueueEdit::Delete(all())).await.1["changed"], 1);
        assert_eq!(waiting(&a, "jobs").await, 0);

        // Put off, and wanted now.
        app.slow.store(0, Ordering::SeqCst);
        let r = a.send_queue("shop", "jobs", br#"{"messages": [{"body": "now", "delay": 600}]}"#).await;
        let ids: serde_json::Value = serde_json::from_slice(&r.body).unwrap();
        let one = Which { ids: vec![ids["ids"][0].as_str().unwrap().into()], sent_until: None };
        assert_eq!(edit(&a, "jobs", QueueEdit::Retry(one)).await.1["changed"], 1);
        assert_eq!(app.had("jobs", 8).await[7], ("now".into(), 1));
        assert_eq!(waiting(&a, "jobs").await, 0);

        // Their queue is gone from the settings. (Paused: none is with the app.)
        edit(&a, "failed", QueueEdit::Pause).await;
        app.answers(|q, _| if q == "jobs" { answer(500, "{}") } else { Ok(ObjResp { status: 503, headers: vec![(NOT_TAKEN.into(), "1".into())], body: "".into() }) });
        send(&a, &["x"], 0.0).await;
        app.had("jobs", 9).await;
        wait_for(&a, "failed", 1).await;
        a.set_queues("shop", queues("[[queue]]\nname = \"failed\"\n")).await.unwrap();
        let (status, e) = edit(&a, "failed", all_dead_now()).await;
        assert!(status == 409 && e["error"].as_str().unwrap().contains("jobs"), "{e}");
    }

    fn all_dead_now() -> QueueEdit {
        QueueEdit::Retry(all())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn another_node_takes_over() {
        let (bed, on_a, on_b) = (Bed::new("moves"), App::new(), App::new());
        let a = bed.node("a", &on_a, JOBS).await;
        on_a.slow.store(300, Ordering::SeqCst);
        on_a.answers(|_, _| Err("cut off".into()));
        send(&a, &["1"], 0.0).await;
        on_a.had("jobs", 1).await;
        // Node a stops while its app has the message.
        on_a.ready.store(false, Ordering::SeqCst);
        // Its app can still send.
        assert_eq!(send(&a, &["2"], 0.0).await, 200);
        tokio::time::sleep(Duration::from_millis(600)).await;
        let b = bed.node("b", &on_b, JOBS).await;
        assert_eq!(on_b.had("jobs", 2).await, [("1".into(), 1), ("2".into(), 1)]);
        assert_eq!((waiting(&b, "jobs").await, on_a.batches("jobs").len()), (0, 1));
        assert!(b.queues.here("shop", &id()).guard.lock().unwrap().at.is_some());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_queue_taken_out_of_the_settings_keeps_its_messages() {
        let (bed, app) = (Bed::new("removed"), App::new());
        let a = bed.node("a", &app, JOBS).await;
        a.set_queues("shop", vec![]).await.unwrap();
        // From a process of the version before.
        assert_eq!(send(&a, &["1"], 0.0).await, 200);
        let at = a.queues.here("shop", &id()).guard.lock().unwrap().at.unwrap();
        a.queues.here("shop", &id()).guard.lock().unwrap().at = Some(1);
        a.fire_queue("shop", &id(), at).await;
        assert_eq!((bed.wakes(), app.batches("jobs").len()), (0, 0));
        a.set_queues("shop", queues(JOBS)).await.unwrap();
        app.had("jobs", 1).await;
        assert_eq!(waiting(&a, "jobs").await, 0);
    }
}
