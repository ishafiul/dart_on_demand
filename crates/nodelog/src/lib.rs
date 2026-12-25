//! The node's log: one line per event (`start`, `req`, `warn`, ...), written
//! off the request path, and the number formatting its lines use. Shared by
//! the node and the services it runs (`platform`, `pgpool`).

pub mod accept;
pub mod format;
pub mod log;

pub use accept::AcceptErrors;
pub use log::Event;
