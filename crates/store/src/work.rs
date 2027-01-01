//! Changes to what an app stores, made from outside it (the console, `dod`).
//!
//! Only nodes write that data, and nodes only call out. So a node waits on
//! the deploy service for such work (`GET /v1/node/work`), does it on
//! whichever node owns the data, and says how it went
//! (`POST /v1/node/work/{id}`).

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde::{Deserialize, Serialize};

use crate::bucket::Manifest;

/// One piece of work, for one app.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Job {
    pub id: String,
    pub app: String,
    /// A [`Task`]. Kept as it came, so a node can say it doesn't know it.
    pub task: serde_json::Value,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Task {
    /// Sets keys of a `[[kv]]` store. Answers `{"written": n}`.
    KvPut { binding: String, entries: Vec<Put> },
    /// Deletes one. Answers `{}`, also if there was none.
    KvDelete { binding: String, key: String },
    /// Sends a message to a `[[queue]]` as the app would. Answers `{"ids": [..]}`.
    QueueSend { queue: String, body: String, delay: f64 },
    /// Changes the queue with this cell id. Answers `{"changed": n, "more": bool}`:
    /// a call changes a part of what is asked, `more` says there is more.
    QueueEdit { queue: String, edit: QueueEdit },
    /// Changes a `[[cron]]` job, by name. Answers `{}`.
    CronEdit { job: String, edit: CronEdit },
    /// Starts a version that isn't live, to see that it starts listening, and
    /// stops it. It gets no requests, cron runs, queue messages or durable
    /// objects. Answers `{"ready_ms": n}`, or 409 with why not and what it
    /// printed.
    Check { manifest: Box<Manifest> },
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum QueueEdit {
    /// Hands out nothing until `Resume`. Messages still come in.
    Pause,
    Resume,
    /// Dead letters go back to the queue they come from, others are due now.
    Retry(Which),
    Delete(Which),
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum CronEdit {
    /// Starts a run, also of a paused job. 409 if one is going on.
    Run,
    /// No runs by the schedule or for the app until `Resume`.
    Pause,
    Resume,
}

/// Messages, but for those the app is handling right now.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Which {
    #[serde(default)]
    pub ids: Vec<String>,
    /// All sent up to this time, ms (to retry: the dead letters of those).
    #[serde(default)]
    pub sent_until: Option<u64>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Put {
    pub key: String,
    #[serde(with = "base64_text")]
    pub value: Vec<u8>,
    /// Seconds until it expires; None: never.
    pub ttl: Option<f64>,
}

/// How it went: an HTTP status, and the result or `{"error": "..."}`.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Done {
    pub status: u16,
    pub body: serde_json::Value,
}

/// The status of a node that doesn't know the task: it is an older version.
pub const UNKNOWN: u16 = 501;

impl Done {
    pub fn ok(body: serde_json::Value) -> Done {
        Done { status: 200, body }
    }

    pub fn error(status: u16, msg: impl Into<String>) -> Done {
        Done { status, body: serde_json::json!({ "error": msg.into() }) }
    }
}

mod base64_text {
    use super::*;
    use serde::{Deserializer, Serializer};

    pub fn serialize<S: Serializer>(v: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&STANDARD.encode(v))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        STANDARD.decode(String::deserialize(d)?).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_travel_as_they_are() {
        let put = Put { key: "a b".into(), value: vec![0, 255, b'x'], ttl: Some(1.5) };
        let task = Task::KvPut { binding: "CACHE".into(), entries: vec![put] };
        let text = serde_json::to_string(&task).unwrap();
        assert!(text.contains(r#""do":"kv_put""#) && text.contains(r#""value":"AP94""#), "{text}");
        assert_eq!(serde_json::from_str::<Task>(&text).unwrap(), task);
        assert!(serde_json::from_str::<Task>(r#"{"do":"make_tea"}"#).is_err());
    }
}
