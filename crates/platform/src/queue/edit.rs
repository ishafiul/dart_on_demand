//! Changes people make to a queue from outside its app: pause it, try
//! messages again, delete them. Runs on the owner, where it is known which
//! messages the app is handling right now: those are left alone.

use std::future::Future;
use std::pin::Pin;

use super::*;
use store::queue::PAUSED;
use store::work::{QueueEdit, Which};

/// Most messages, and bytes, changed at a time. The answer says if there are
/// more.
const MAX_PICKED: usize = 500;
const MAX_PICKED_BYTES: usize = 4 << 20;

type Boxed<T> = Pin<Box<dyn Future<Output = T> + Send>>;

/// Messages kept from being handled while they are changed.
struct Picked {
    objects: Arc<Objects>,
    app: String,
    id: String,
    messages: Vec<(Key, Msg)>,
    more: bool,
}

impl Drop for Picked {
    fn drop(&mut self) {
        let q = self.objects.queues.here(&self.app, &self.id);
        let mut w = q.work.lock().unwrap();
        for (k, _) in &self.messages {
            w.taken.remove(k);
        }
    }
}

impl Objects {
    /// Answers `{"changed": n, "more": bool}`. An older node takes the event
    /// for another one and answers with nothing.
    /// Boxed: `call`, which runs it, is also what it sends dead letters with.
    pub(super) fn edit_queue(self: Arc<Self>, app: String, id: String, cell: Arc<Cell>, edit: QueueEdit) -> Boxed<ObjResp> {
        // Its own task: whoever asked may go away halfway.
        let work: Boxed<Result<(usize, bool), KvError>> = Box::pin(async move {
            let r = match edit {
                QueueEdit::Pause => self.pause_queue(&app, &id, &cell, true).await,
                QueueEdit::Resume => self.pause_queue(&app, &id, &cell, false).await,
                QueueEdit::Delete(which) => self.delete_messages(&app, &id, &cell, which).await,
                QueueEdit::Retry(which) => self.retry_messages(&app, &id, &cell, which).await,
            };
            let me = self.clone();
            let _ = tokio::task::spawn_blocking(move || me.look(&app, &id)).await;
            r
        });
        let done = tokio::spawn(work);
        Box::pin(async move {
            match done.await.unwrap_or_else(|e| Err(KvError::internal(e.to_string()))) {
                Ok((changed, more)) => ObjResp {
                    status: 200,
                    headers: vec![("content-type".into(), "application/json".into())],
                    body: serde_json::json!({ "changed": changed, "more": more }).to_string().into(),
                },
                Err(e) => node_error(e.status, e.msg),
            }
        })
    }

    async fn pause_queue(self: &Arc<Self>, app: &str, id: &str, cell: &Arc<Cell>, pause: bool) -> Result<(usize, bool), KvError> {
        let (me, a, i, c) = (self.clone(), app.to_string(), id.to_string(), cell.clone());
        blocking(move || {
            let q = me.queues.here(&a, &i);
            {
                let mut g = q.guard.lock().unwrap();
                g.at_epoch(&c);
                if g.paused == pause {
                    return Ok((0, false));
                }
                c.write_all(vec![match pause {
                    true => Op::Put(PAUSED.to_vec(), 0, b"1".to_vec()),
                    false => Op::Delete(PAUSED.to_vec()),
                }])?;
                g.paused = pause;
                // Nothing to wake for. If this fails, it goes when it comes up.
                if let Some(at) = g.at.filter(|_| pause) {
                    if me.kv.store().delete(&wake_key(&a, QUEUE, &i, at)).is_ok() {
                        g.at = None;
                    }
                }
            }
            if !pause {
                me.keep_guard(&a, &i, &c, None, true)?;
            }
            Ok((1, false))
        })
        .await
    }

    /// The messages `which` names that `takes` wants and that aren't being
    /// handled.
    async fn pick(self: &Arc<Self>, app: &str, id: &str, cell: &Arc<Cell>, which: Which, takes: impl Fn(&Msg) -> bool + Send + 'static) -> Result<Picked, KvError> {
        let mut p = Picked { objects: self.clone(), app: app.into(), id: id.into(), messages: vec![], more: false };
        let cell = cell.clone();
        blocking(move || {
            let q = p.objects.queues.here(&p.app, &p.id);
            let mut w = q.work.lock().unwrap();
            let ids: HashSet<&str> = which.ids.iter().map(|i| i.as_str()).collect();
            let mut bytes = 0;
            let r = cell.scan(b"m/", |k, v| {
                if w.taken.contains(k) {
                    return true;
                }
                let Ok(m) = serde_json::from_slice::<Msg>(v) else { return true };
                if !(ids.contains(m.id.as_str()) || which.sent_until.is_some_and(|at| m.sent <= at)) || !takes(&m) {
                    return true;
                }
                if p.messages.len() == MAX_PICKED || bytes > MAX_PICKED_BYTES {
                    p.more = true;
                    return false;
                }
                bytes += m.body.len();
                p.messages.push((k.to_vec(), m));
                true
            });
            w.taken.extend(p.messages.iter().map(|(k, _)| k.clone()));
            drop(w);
            r.map(|_| p)
        })
        .await
    }

    async fn delete_messages(self: &Arc<Self>, app: &str, id: &str, cell: &Arc<Cell>, which: Which) -> Result<(usize, bool), KvError> {
        let p = self.pick(app, id, cell, which, |_| true).await?;
        let ops: Vec<Op> = p.messages.iter().map(|(k, _)| Op::Delete(k.clone())).collect();
        let c = cell.clone();
        if !ops.is_empty() {
            blocking(move || c.write_all(ops)).await?;
        }
        Ok((p.messages.len(), p.more))
    }

    /// A dead letter goes back to the queue it comes from, as a new message;
    /// any other is due now.
    async fn retry_messages(self: &Arc<Self>, app: &str, id: &str, cell: &Arc<Cell>, which: Which) -> Result<(usize, bool), KvError> {
        let queues = self.queues.of(app).unwrap_or_default();
        let all = which.sent_until.is_some();
        let gone = Arc::new(Mutex::new(None));
        let g = gone.clone();
        let p = self
            .pick(app, id, cell, which, move |m| match &m.from {
                Some(from) => {
                    let there = queues.iter().any(|q| q.name == from.queue);
                    if !there {
                        *g.lock().unwrap() = Some(from.queue.clone());
                    }
                    there
                }
                // Of all, only the dead ones: the rest are tried anyway.
                None => !all,
            })
            .await?;
        if let (true, Some(queue)) = (p.messages.is_empty(), gone.lock().unwrap().take()) {
            return Err(KvError { status: 409, msg: format!("these come from the queue {queue}, which isn't in the app's settings any more: put it back first") });
        }
        // Into the other queue before out of this one, as when they came.
        let (dead, waiting): (Vec<_>, Vec<_>) = p.messages.iter().partition(|(_, m)| m.from.is_some());
        let mut rest = dead.as_slice();
        while let Some((_, first)) = rest.first() {
            let queue = &first.from.as_ref().unwrap().queue;
            let mut bytes = 0;
            let n = rest
                .iter()
                .take(MAX_MESSAGES)
                .take_while(|(_, m)| {
                    bytes += m.body.len();
                    m.from.as_ref().is_some_and(|f| f.queue == *queue) && (bytes <= MAX_BYTES || bytes == m.body.len())
                })
                .count();
            let (now, later) = rest.split_at(n);
            let new = now.iter().map(|(_, m)| New { body: m.body.clone(), delay: 0.0, from: None }).collect();
            let s = serde_json::to_vec(&Sending { messages: new, again: true }).unwrap_or_default();
            let to = target(&cell_id(queue));
            let r = self.call(app, &to, event(SEND, s), false).await;
            if !(200..300).contains(&r.status) {
                let why = crate::error_in(&r.body).unwrap_or_else(|| r.status.to_string());
                return Err(KvError { status: r.status, msg: format!("{queue} can't take them: {why}") });
            }
            let ops = now.iter().map(|(k, _)| Op::Delete(k.clone())).collect();
            let c = cell.clone();
            blocking(move || c.write_all(ops)).await?;
            rest = later;
        }
        if !waiting.is_empty() {
            let now = now_ms();
            let mut ops = Vec::with_capacity(waiting.len() * 2);
            for (k, m) in waiting.iter().filter(|(k, _)| visible(k).is_some_and(|at| at > now)) {
                ops.push(put(m, now));
                ops.push(Op::Delete(k.clone()));
            }
            let (me, a, i, c) = (self.clone(), app.to_string(), id.to_string(), cell.clone());
            blocking(move || {
                let q = me.queues.here(&a, &i);
                {
                    let mut g = q.guard.lock().unwrap();
                    g.at_epoch(&c);
                    me.guard_by(&a, &i, &mut g, now + GUARD_MS)?;
                }
                if !ops.is_empty() {
                    c.write_all(ops)?;
                }
                // Also if the app took nothing until now.
                let mut w = q.work.lock().unwrap();
                (w.hold, w.refused) = (0, 0);
                Ok(())
            })
            .await?;
        }
        Ok((p.messages.len(), p.more))
    }
}
