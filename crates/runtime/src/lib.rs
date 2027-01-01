//! On-demand runtime for Dart `.aot` apps.
//!
//! A request names an app (`Host: hello.localhost` or `x-app: hello`). The node
//! starts the app's process on first use, proxies requests to it over a Unix
//! socket, and stops it when idle. See `ARCHITECTURE.md` for how the parts fit
//! and where planned features go.
//!
//! The bucket format (deployed builds, versions, settings) is the `store`
//! crate, shared with the `dod` CLI that writes it.
//!
//! Layers, each depending only on the ones above it:
//!
//! - [`config`]: settings from the environment.
//! - [`telemetry`]: console log, process CPU/memory sampling, request log, stats.
//! - [`catalog`]: which apps exist and where their artifact is (a directory,
//!   or a bucket with versions).
//! - [`launcher`]: how an app's process is started (today: `dartaotruntime`).
//! - [`upstream`]: kept-alive HTTP connections to one app process.
//! - [`apps`]: per-app state, the registry, and the supervisor (start, stop, crash).
//! - [`proxy`]: the public HTTP server: pick the app, admit, forward.
//! - [`router`]: on the main node, shares visitors' requests with the others.
//! - [`node`]: wires everything together and runs until a signal.

pub mod apps;
pub mod catalog;
pub mod config;
pub mod launcher;
pub mod node;
pub mod proxy;
pub mod router;
pub mod telemetry;
pub mod upstream;

// Services the node runs for apps, in their own crates; re-exported under the
// names the node's code uses.
pub use pgpool as pg;
pub use platform;
