//! What a `[[queue]]`'s cell holds (binding [`QUEUE`](crate::kv::QUEUE), see
//! [`crate::kv`]). The runtime writes it; the deploy service reads it to show
//! an app's queues in the console.
//!
//! ```text
//! m/<when it may be handled, ms, 16 hex digits>/<message id>    a waiting Msg
//! paused                                                        there while nothing is handed out
//! sent                                                          ["2026-12", n]: messages sent that month
//! ```
//!
//! A message stays under its key while the app handles it: which ones are
//! being handled is only in the owner's memory.

use serde::{Deserialize, Serialize};

pub const SENT: &[u8] = b"sent";
/// Paused from the console or with `dod`: messages come in and wait.
pub const PAUSED: &[u8] = b"paused";
/// What waiting messages' keys start with.
pub const MESSAGES: &[u8] = b"m/";

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Msg {
    pub id: String,
    /// When it was sent, ms.
    pub sent: u64,
    /// Failed attempts so far.
    pub tries: u32,
    /// JSON, as the app sent it.
    pub body: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<Origin>,
}

/// Where a dead letter comes from.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Origin {
    pub queue: String,
    pub id: String,
    pub error: String,
}

/// The id of the cell of the queue called `name`.
pub fn cell_id(name: &str) -> String {
    crate::kv::id_from_name(crate::kv::QUEUE, name)
}

pub fn key(visible: u64, id: &str) -> Vec<u8> {
    format!("m/{visible:016x}/{id}").into_bytes()
}

/// When the message under `key` may be handled; None: not a message.
pub fn visible(key: &[u8]) -> Option<u64> {
    let at = key.strip_prefix(MESSAGES)?.get(..16)?;
    u64::from_str_radix(std::str::from_utf8(at).ok()?, 16).ok()
}

/// The month and its count, from [`SENT`]'s value.
pub fn sent(value: &[u8]) -> Option<(String, u64)> {
    serde_json::from_slice(value).ok()
}
