//! Durable object alarms: "wake this object at 12:00", kept even if the app
//! sleeps, the object moves or its node dies.
//!
//! An alarm is part of the object's cell (an `Op::Alarm` in its log), so it
//! moves with the object. Before a node acknowledges a `setAlarm`, it also
//! writes a **wake entry** to the bucket, `kv/alarms/<app>@<BINDING>@<id>@<at>`,
//! and removes the previous one.
//!
//! Every node keeps a timer for the alarms it knows: those set through it,
//! and those it finds by listing the wake entries once a minute (so an
//! alarm whose node died still fires, on another one). At the time, it asks
//! the object's owner to fire it. The owner fires it only if it is still
//! due, delivers it to the object (starting the app if needed), and clears
//! it unless the handler set a new one. A failed handler is retried with
//! backoff, up to [`MAX_RETRIES`] times.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::Notify;

use super::kv::log::Op;
use super::kv::now_ms;
use super::objects::{ObjReq, Objects, Target};
use super::sockets::short;
use nodelog::log::{log, Event};

/// Failed alarm handlers are retried this many times, then dropped.
pub const MAX_RETRIES: u32 = 6;
/// How often the wake entries are listed.
const SCAN_EVERY: Duration = Duration::from_secs(60);

pub use store::kv::{parse_wake, wake_key, ALARMS as PREFIX};

/// One alarm to fire: (at, app, binding, id).
type Due = (u64, String, String, String);

#[derive(Default)]
pub struct Schedule {
    due: Mutex<BTreeSet<Due>>,
    wake: Notify,
    /// Alarms being fired on this node (as their owner).
    firing: Mutex<HashSet<(String, String, String)>>,
    /// Failed attempts so far, per object.
    retries: Mutex<HashMap<(String, String, String), u32>>,
}

impl Schedule {
    pub fn add(&self, app: &str, binding: &str, id: &str, at: u64) {
        self.due.lock().unwrap().insert((at, app.into(), binding.into(), id.into()));
        self.wake.notify_one();
    }

    fn take_due(&self, now: u64) -> (Vec<Due>, Option<u64>) {
        let mut due = self.due.lock().unwrap();
        let mut out = Vec::new();
        while let Some(first) = due.first().cloned() {
            if first.0 > now {
                return (out, Some(first.0));
            }
            due.pop_first();
            out.push(first);
        }
        (out, None)
    }

    /// Marks an alarm as being fired here; false if it already is.
    pub(crate) fn started(&self, key: &(String, String, String)) -> bool {
        self.firing.lock().unwrap().insert(key.clone())
    }

    pub(crate) fn finished(&self, key: &(String, String, String)) {
        self.firing.lock().unwrap().remove(key);
    }

    pub fn len(&self) -> usize {
        self.due.lock().unwrap().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl Objects {
    /// Fires alarms as they come due, and finds other nodes' once a minute.
    pub(crate) fn start_alarms(self: &Arc<Self>) {
        let me = self.clone();
        tokio::spawn(async move {
            loop {
                let (due, next) = me.alarms.take_due(now_ms());
                for (at, app, binding, id) in due {
                    let me = me.clone();
                    tokio::spawn(async move {
                        if binding == store::kv::CRON {
                            me.fire_cron(&app, &id).await
                        } else if binding == store::kv::QUEUE {
                            me.fire_queue(&app, &id, at).await
                        } else {
                            me.fire(&app, &binding, &id, at).await
                        }
                    });
                }
                let wait = next.map_or(SCAN_EVERY, |n| Duration::from_millis(n.saturating_sub(now_ms())).min(SCAN_EVERY));
                tokio::select! {
                    _ = tokio::time::sleep(wait) => {}
                    _ = me.alarms.wake.notified() => {}
                }
            }
        });
        let me = self.clone();
        tokio::spawn(async move {
            loop {
                let kv = me.kv.clone();
                let found = tokio::task::spawn_blocking(move || kv.store().children(PREFIX)).await;
                if let Ok(Ok(names)) = found {
                    for (app, binding, id, at) in names.iter().filter_map(|n| parse_wake(n)) {
                        me.alarms.add(&app, &binding, &id, at);
                    }
                }
                tokio::time::sleep(SCAN_EVERY).await;
            }
        });
    }

    /// After an alarm changed in its cell, from `before` to `at` (0: none):
    /// the wake entry that lets any node fire it, and this node's timer.
    pub(crate) fn alarm_moved(&self, app: &str, t: &Target, before: Option<u64>, at: u64) -> Result<(), String> {
        let store = self.kv.store();
        if at != 0 {
            store.put(&wake_key(app, &t.binding, &t.id, at), b"").map_err(|e| format!("the alarm is saved but its wake entry isn't: {e}"))?;
            self.alarms.add(app, &t.binding, &t.id, at);
        }
        if let Some(old) = before.filter(|old| *old != at) {
            let _ = store.delete(&wake_key(app, &t.binding, &t.id, old));
        }
        Ok(())
    }

    /// Asks the object's owner (maybe this node) to fire its alarm.
    pub(crate) async fn fire(self: &Arc<Self>, app: &str, binding: &str, id: &str, at: u64) {
        // Offline: it waits. The entry is listed again within a minute.
        if !self.live(app) {
            return;
        }
        let t = Target { binding: binding.into(), id: id.into(), name: None };
        let trusted = vec![("x-dod-event".to_string(), "alarm".to_string()), ("x-dod-alarm-at".to_string(), at.to_string())];
        let req = ObjReq { method: "POST".into(), path: "/".into(), headers: vec![], body: Default::default(), trusted };
        let r = self.call(app, &t, req, false).await;
        if !(200..300).contains(&r.status) {
            // The owner couldn't be reached or asked: try again later. (An
            // owner that ran the handler retries failures itself.)
            log(Event::Warn, app, format!("{binding} {}: alarm not fired yet: {} {}", short(id), r.status, String::from_utf8_lossy(&r.body)));
            self.alarms.add(app, binding, id, now_ms() + 30_000);
        }
    }

    /// On the owner: runs the alarm if it is still due. Answers 2xx when
    /// done with it (fired, skipped, or rescheduled after a failure).
    pub(crate) async fn fire_here(self: &Arc<Self>, app: &str, t: &Target, epoch: u64, mut req: ObjReq) -> super::objects::ObjResp {
        // Offline: not a failed try, so the alarm isn't dropped.
        if !self.live(app) {
            return super::objects::ObjResp::empty(503);
        }
        let key = (app.to_string(), t.binding.clone(), t.id.clone());
        let Some(cell) = self.kv.open_cell(app, &t.cell()) else { return super::objects::ObjResp::empty(503) };
        let now = now_ms();
        let due = match cell.alarm() {
            Some(at) if at <= now + 50 => at,
            Some(later) => {
                self.alarms.add(app, &t.binding, &t.id, later);
                return super::objects::ObjResp::empty(204);
            }
            None => return super::objects::ObjResp::empty(204),
        };
        if !self.alarms.firing.lock().unwrap().insert(key.clone()) {
            return super::objects::ObjResp::empty(204); // already firing here
        }
        let retry = *self.alarms.retries.lock().unwrap().get(&key).unwrap_or(&0);
        req.trusted.push(("x-dod-alarm-retry".into(), retry.to_string()));
        req.trusted.retain(|(k, _)| k != "x-dod-alarm-at");
        req.trusted.push(("x-dod-alarm-at".into(), due.to_string()));
        let r = self.deliver_here(app, t, epoch, req).await;
        let ok = (200..300).contains(&r.status);
        let done = ok || retry + 1 >= MAX_RETRIES;
        if done {
            self.alarms.retries.lock().unwrap().remove(&key);
            // Cleared unless the handler set another one meanwhile.
            if cell.alarm() == Some(due) {
                let kv = self.kv.clone();
                let (a, b, i) = (app.to_string(), t.binding.clone(), t.id.clone());
                let _ = tokio::task::spawn_blocking(move || -> Result<(), String> {
                    cell.write_all(vec![Op::Alarm(0)]).map_err(|e| e.msg)?;
                    kv.store().delete(&wake_key(&a, &b, &i, due))
                })
                .await;
            }
            if !ok {
                log(Event::Warn, app, format!("{} {}: alarm failed {MAX_RETRIES} times, dropped: {}", t.binding, short(&t.id), String::from_utf8_lossy(&r.body)));
            }
        } else {
            self.alarms.retries.lock().unwrap().insert(key.clone(), retry + 1);
            let backoff = 2_000u64 << retry.min(8);
            self.alarms.add(app, &t.binding, &t.id, now + backoff);
        }
        self.alarms.firing.lock().unwrap().remove(&key);
        super::objects::ObjResp::empty(if ok { 200 } else { 202 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wake_keys_round_trip() {
        let id = "ab".repeat(32);
        let k = wake_key("shop", "ROOMS", &id, 1_800_000_000_000);
        let name = k.strip_prefix(PREFIX).unwrap();
        assert_eq!(parse_wake(name), Some(("shop".into(), "ROOMS".into(), id, 1_800_000_000_000)));
        assert_eq!(parse_wake("x@y"), None);
        assert_eq!(parse_wake("shop@rooms@ab@1"), None);
    }

    #[test]
    fn takes_what_is_due() {
        let s = Schedule::default();
        s.add("a", "B", "1", 100);
        s.add("a", "B", "2", 300);
        let (due, next) = s.take_due(200);
        assert_eq!((due.len(), next), (1, Some(300)));
        assert_eq!(s.len(), 1);
    }
}
