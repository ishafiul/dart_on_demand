use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

/// An app's queues and the messages it sent this month.
#[derive(Serialize, ToSchema)]
pub struct QueuesOverview {
    /// The month messages are counted in, UTC: `2026-12`.
    pub month: String,
    /// Messages sent this month, over all its queues. Retries and dead
    /// letters don't count.
    pub sent: u64,
    /// Messages allowed per month; none means no limit.
    pub limit: Option<u64>,
    /// When the count starts again: `2027-01-01`.
    pub resets_on: String,
    /// Those in the live version's settings, in their order, then others
    /// that still have messages.
    pub queues: Vec<AppQueue>,
}

/// A `[[queue]]`. Its messages are due, or put off (a delay, or the wait
/// before a retry).
#[derive(Serialize, ToSchema)]
pub struct AppQueue {
    pub id: String,
    /// None if no version of the app says what it was called.
    pub name: Option<String>,
    /// In the live version's settings. Messages of a queue that isn't wait
    /// until it is again, or 14 days.
    pub declared: bool,
    /// Paused from the console or with `dod`: messages come in and wait.
    pub paused: bool,
    /// Messages due now, with those being handled.
    pub due: u64,
    /// Messages put off until later.
    pub later: u64,
    /// Those of both that failed before.
    pub retrying: u64,
    /// Those of both that another queue gave up on.
    pub dead_letters: u64,
    /// Since when the longest waiting message is due, ms since the epoch.
    pub due_since: Option<u64>,
    /// When the first of the later ones is due, ms since the epoch.
    pub next_due: Option<u64>,
    /// Messages sent to it this month.
    pub sent: u64,
    /// The queue its messages move to when every try failed.
    pub dead_letter: Option<String>,
    /// Tries after the first.
    pub max_retries: Option<u32>,
    /// The node serving it now; none while no node has it.
    pub node: Option<String>,
}

#[derive(Deserialize, ToSchema)]
pub struct ChangeQueue {
    /// True: hand out no messages until it is false again.
    pub paused: bool,
}

#[derive(Deserialize, ToSchema)]
pub struct SendMessage {
    /// The message: JSON, as text.
    pub body: String,
    /// Seconds before it may be handled, up to 7 days.
    #[serde(default)]
    pub delay: f64,
}

#[derive(Serialize, ToSchema)]
pub struct SentMessage {
    pub id: String,
}

/// Which messages: some by their ids, or all.
#[derive(Deserialize, ToSchema)]
pub struct WhichMessages {
    /// At most 500.
    #[serde(default)]
    pub ids: Vec<String>,
    #[serde(default)]
    pub all: bool,
}

#[derive(Serialize, ToSchema)]
pub struct MessagesChanged {
    /// Messages the app was handling at that moment are left out.
    pub changed: u64,
}

#[derive(Deserialize, IntoParams)]
pub struct MessagesQuery {
    /// The `cursor` of the previous page.
    pub cursor: Option<String>,
    /// Messages per page, 1 to 100 (default 50).
    pub limit: Option<usize>,
}

#[derive(Serialize, ToSchema)]
pub struct QueueMessagePage {
    /// In the order they are due.
    pub messages: Vec<QueueMessage>,
    /// Where the next page starts; none on the last page.
    pub cursor: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub struct QueueMessage {
    pub id: String,
    /// When it was sent, ms since the epoch.
    pub sent_at: u64,
    /// When it may be handled, ms since the epoch.
    pub due_at: u64,
    /// When it is dropped if nothing handled it, ms since the epoch.
    pub expires_at: u64,
    /// Attempts that failed.
    pub tries: u32,
    /// Its JSON, up to 16 KB of it.
    pub body: String,
    /// The whole JSON's size in bytes.
    pub size: u64,
    /// Only the start of the body is here.
    pub truncated: bool,
    /// Set on a dead letter.
    pub from: Option<QueueOrigin>,
}

/// The queue that gave up on a message.
#[derive(Serialize, ToSchema)]
pub struct QueueOrigin {
    pub queue: String,
    /// The message's id there.
    pub id: String,
    /// Why the last attempt failed.
    pub error: String,
}
