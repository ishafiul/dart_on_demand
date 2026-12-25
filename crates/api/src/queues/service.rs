use std::collections::HashMap;
use std::sync::Arc;

use futures_util::{StreamExt, TryStreamExt};
use serde::Deserialize;
use store::bucket::Bucket;
use store::kv::{self, View};
use store::queue::{self, Msg};

use super::model::{AppQueue, MessagesQuery, QueueMessage, QueueMessagePage, QueueOrigin, QueuesOverview};
use crate::error::{blocking, ApiError, ApiResult};
use crate::kv::{live, now_ms, this_month, KvService};

/// Messages allowed per app per month when no node has said otherwise (the
/// nodes' default, `RUNTIME_QUEUE_LIMIT`).
pub const DEFAULT_LIMIT: u64 = 30_000;

/// Most of a message shown.
const SHOW: usize = 16 << 10;
/// Queues read at once.
const READS: usize = 8;

#[derive(Clone)]
pub struct QueueService {
    bucket: Arc<Bucket>,
    /// Reads the cells.
    kv: KvService,
}

#[derive(Deserialize, Default)]
struct SettingsFile {
    #[serde(default)]
    queue: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    name: String,
    max_retries: Option<u32>,
    dead_letter: Option<String>,
}

fn entries(settings: &str) -> Vec<Entry> {
    toml::from_str::<SettingsFile>(settings).unwrap_or_default().queue
}

/// Waiting messages in the order they are due: key, when, when it's dropped,
/// message.
fn waiting(view: &View, now: u64) -> impl Iterator<Item = (&[u8], u64, u64, Msg)> {
    view.data
        .range(queue::MESSAGES.to_vec()..)
        .take_while(|(k, _)| k.starts_with(queue::MESSAGES))
        .filter(move |(_, (until, _))| live(*until, now))
        .filter_map(|(k, (until, v))| Some((k.as_slice(), queue::visible(k)?, *until, serde_json::from_slice(v).ok()?)))
}

impl QueueService {
    pub fn new(bucket: Arc<Bucket>, kv: KvService) -> QueueService {
        QueueService { bucket, kv }
    }

    pub async fn overview(&self, app: &str, limit: Option<Option<u64>>) -> ApiResult<QueuesOverview> {
        let now = now_ms();
        let (month, resets_on) = this_month(now);
        let (b, a) = (self.bucket.clone(), app.to_string());
        let (declared, cells) = blocking(move || {
            let declared = b.current(&a)?.map(|m| entries(&m.settings)).unwrap_or_default();
            let cells: Vec<String> =
                kv::bindings(&*b.store, &a)?.iter().filter_map(|c| c.strip_prefix(kv::QUEUE)?.strip_prefix('.').map(String::from)).collect();
            Ok((declared, cells))
        })
        .await?;

        let mut found: Vec<(String, Option<Entry>)> = declared.into_iter().map(|e| (queue::cell_id(&e.name), Some(e))).collect();
        for id in cells {
            if !found.iter().any(|(i, _)| *i == id) {
                found.push((id, None));
            }
        }
        let month_ = month.as_str();
        let mut queues: Vec<AppQueue> = futures_util::stream::iter(found)
            .map(|(id, entry)| async move {
                let read = self.kv.read_cell(app, &format!("{}.{id}", kv::QUEUE)).await?;
                let mut q = AppQueue {
                    id,
                    declared: entry.is_some(),
                    paused: false,
                    due: 0,
                    later: 0,
                    retrying: 0,
                    dead_letters: 0,
                    due_since: None,
                    next_due: None,
                    sent: 0,
                    max_retries: entry.as_ref().map(|e| e.max_retries.unwrap_or(store::settings::QUEUE_RETRIES_DEFAULT)),
                    dead_letter: entry.as_ref().and_then(|e| e.dead_letter.clone()),
                    name: entry.map(|e| e.name),
                    node: None,
                };
                if let Some(r) = read {
                    q.paused = r.view.data.contains_key(queue::PAUSED);
                    for (_, at, _, m) in waiting(&r.view, now) {
                        if at <= now {
                            q.due += 1;
                            q.due_since.get_or_insert(at);
                        } else {
                            q.later += 1;
                            q.next_due.get_or_insert(at);
                        }
                        q.retrying += u64::from(m.tries > 0);
                        q.dead_letters += u64::from(m.from.is_some());
                    }
                    q.sent = r.view.data.get(queue::SENT).and_then(|(_, v)| queue::sent(v)).filter(|(m, _)| m == month_).map_or(0, |(_, n)| n);
                    q.node = r.node;
                }
                Ok::<_, ApiError>(q)
            })
            .buffered(READS)
            .try_collect()
            .await?;
        let sent = queues.iter().map(|q| q.sent).sum();
        queues.retain(|q| q.declared || q.due + q.later > 0);

        // A cell only has its name's hash: an earlier version's settings know
        // the name.
        if queues.iter().any(|q| q.name.is_none()) {
            let (b, a) = (self.bucket.clone(), app.to_string());
            let versions = blocking(move || b.versions(&a)).await?;
            let names: HashMap<String, String> =
                versions.iter().flat_map(|v| entries(&v.settings)).map(|e| (queue::cell_id(&e.name), e.name)).collect();
            for q in queues.iter_mut().filter(|q| q.name.is_none()) {
                q.name = names.get(&q.id).cloned();
            }
        }
        Ok(QueuesOverview { month, sent, limit: limit.unwrap_or(Some(DEFAULT_LIMIT)), resets_on, queues })
    }

    /// The queue's name, if the live version has it, and the node that has it
    /// now. An error if there is no such queue.
    pub(crate) async fn owner(&self, app: &str, id: &str) -> ApiResult<(Option<String>, Option<String>)> {
        let none = || ApiError::NotFound(format!("no queue {id:?}"));
        if !kv::valid_id(id) {
            return Err(none());
        }
        let (b, a, cell) = (self.bucket.clone(), app.to_string(), format!("{}.{id}", kv::QUEUE));
        let (owner, declared) = blocking(move || {
            let declared = b.current(&a)?.map(|m| entries(&m.settings)).unwrap_or_default();
            Ok((kv::owner(&*b.store, &a, &cell)?, declared))
        })
        .await?;
        let name = declared.into_iter().map(|e| e.name).find(|n| queue::cell_id(n) == id);
        if owner.is_none() && name.is_none() {
            return Err(none());
        }
        Ok((name, owner.map(|o| o.node).filter(|n| !n.is_empty())))
    }

    pub async fn messages(&self, app: &str, id: &str, q: MessagesQuery) -> ApiResult<QueueMessagePage> {
        if !kv::valid_id(id) {
            return Err(ApiError::NotFound(format!("no queue {id:?}")));
        }
        let mut page = QueueMessagePage { messages: vec![], cursor: None };
        // Declared but never used, or unknown: nothing waits there.
        let Some(r) = self.kv.read_cell(app, &format!("{}.{id}", kv::QUEUE)).await? else { return Ok(page) };
        let limit = q.limit.unwrap_or(50).clamp(1, 100);
        let start = q.cursor.unwrap_or_default();
        let mut last = "";
        for (key, due_at, expires_at, m) in waiting(&r.view, now_ms()).skip_while(|(k, ..)| *k <= start.as_bytes()) {
            if page.messages.len() == limit {
                page.cursor = Some(last.to_string());
                break;
            }
            last = std::str::from_utf8(key).unwrap_or_default();
            let size = m.body.len();
            let mut body = m.body;
            body.truncate(body.floor_char_boundary(SHOW));
            page.messages.push(QueueMessage {
                id: m.id,
                sent_at: m.sent,
                due_at,
                expires_at,
                tries: m.tries,
                truncated: body.len() < size,
                body,
                size: size as u64,
                from: m.from.map(|f| QueueOrigin { queue: f.queue, id: f.id, error: f.error }),
            });
        }
        Ok(page)
    }
}
