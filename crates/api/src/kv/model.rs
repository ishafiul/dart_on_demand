use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

/// An app's stores and its writes this month.
#[derive(Serialize, ToSchema)]
pub struct KvOverview {
    /// The month writes are counted in, UTC: `2026-11`.
    pub month: String,
    /// Writes (puts and deletes) this month, over all its stores and durable
    /// objects.
    pub writes: u64,
    /// Writes allowed per month; none means no limit.
    pub write_limit: Option<u64>,
    /// When the count starts again: `2026-12-01`.
    pub resets_on: String,
    pub stores: Vec<KvStore>,
    /// Its durable object namespaces.
    pub objects: Vec<KvObjects>,
    /// What is open or waiting right now.
    pub live: KvLive,
}

/// Right now, over all nodes.
#[derive(Serialize, ToSchema)]
pub struct KvLive {
    /// WebSockets the app serves itself (they keep it awake).
    pub websockets: u64,
    /// Its durable objects' WebSockets, held by the nodes (the app can sleep).
    pub object_websockets: u64,
    /// Durable object alarms waiting to fire.
    pub alarms: u64,
    /// When the next one is due, ms since the epoch.
    pub next_alarm: Option<u64>,
}

/// A `[[durable_objects]]` namespace.
#[derive(Serialize, ToSchema)]
pub struct KvObjects {
    pub binding: String,
    /// In the live version's settings.
    pub declared: bool,
    /// Objects with storage in the bucket.
    pub objects: u64,
    /// Open WebSockets of these objects.
    pub websockets: u64,
    /// Alarms waiting to fire.
    pub alarms: u64,
    /// When the next one is due, ms since the epoch.
    pub next_alarm: Option<u64>,
}

/// One store (a `[[kv]]` binding).
#[derive(Serialize, ToSchema)]
pub struct KvStore {
    pub binding: String,
    /// In the live version's settings. A store that isn't still has its
    /// data, but the app can't reach it.
    pub declared: bool,
    /// Keys, not counting expired ones.
    pub keys: u64,
    /// Keys and values together.
    pub bytes: u64,
    /// Writes this month.
    pub writes: u64,
    /// The node serving it now; none while no node has it.
    pub node: Option<String>,
}

#[derive(Deserialize, IntoParams)]
pub struct KeysQuery {
    /// Only keys starting with this.
    pub prefix: Option<String>,
    /// The `cursor` of the previous page.
    pub cursor: Option<String>,
    /// Keys per page, 1 to 1000 (default 100).
    pub limit: Option<usize>,
}

#[derive(Serialize, ToSchema)]
pub struct KvKeyPage {
    pub keys: Vec<KvKey>,
    /// Where the next page starts; none on the last page.
    pub cursor: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub struct KvKey {
    pub name: String,
    /// The value's size in bytes.
    pub size: u64,
    /// When it expires, ms since the epoch; none if it doesn't.
    pub expires_at: Option<u64>,
}

#[derive(Deserialize, IntoParams)]
pub struct ValueQuery {
    pub key: String,
}

/// A key with its whole value, as text or else in base64.
#[derive(Serialize, Deserialize, ToSchema)]
pub struct KvEntry {
    pub key: String,
    /// The value, if it is text (UTF-8).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// The value in base64, if it isn't.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base64: Option<String>,
    /// When it expires, ms since the epoch; none if it doesn't.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<u64>,
    /// When setting a key: seconds until it expires, instead of `expires_at`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttl: Option<f64>,
}

#[derive(Serialize, ToSchema)]
pub struct KvEntryPage {
    pub entries: Vec<KvEntry>,
    /// Where the next page starts; none on the last page.
    pub cursor: Option<String>,
}

#[derive(Deserialize, ToSchema)]
pub struct SetKeys {
    /// At most 1000, and 8 MB with their values. Of a key that is in it more
    /// than once, the last counts.
    pub entries: Vec<KvEntry>,
}

#[derive(Serialize, ToSchema)]
pub struct KeysSet {
    pub written: u64,
    /// Left out: they had expired already.
    pub expired: u64,
}

/// A value, for reading in the console.
#[derive(Serialize, ToSchema)]
pub struct KvValue {
    pub key: String,
    pub size: u64,
    pub expires_at: Option<u64>,
    /// The value as text, if it is UTF-8 (up to 64 KB of it).
    pub text: Option<String>,
    /// Its first bytes in hex, if it isn't text.
    pub hex: Option<String>,
    /// Only the start is shown.
    pub truncated: bool,
}
