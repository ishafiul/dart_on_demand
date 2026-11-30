//! Low-level reporting used by every layer: the console log, number
//! formatting, and CPU/memory of a process. The request log lives in
//! `proxy::reqlog`, the periodic stats in `node::stats`. A metrics exporter
//! (Prometheus, a control plane) would read the same counters.

pub mod format;
pub mod history;
pub mod log;
pub mod minutes;
pub mod procstat;
pub mod recent;

pub use log::Event;
