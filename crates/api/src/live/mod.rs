//! What's happening on the nodes right now, for the console: each app's
//! state (serving, idle, stopped), CPU and memory, and its newest requests.
//!
//! Nodes report every couple of seconds (`POST /v1/node/report`, with their
//! node token). Reports are kept in memory only: they're about now, and a
//! restart of the service just waits for the next ones. Team members read
//! their apps' (`GET /v1/apps/{name}/live`). Finished minutes, the request
//! log, what apps print and their total counts go to the database.

mod counts;
mod handlers;
pub mod model;
pub mod output;
mod service;

pub use handlers::router;
pub use counts::FROM_MINUTES;
pub use service::LiveService;
