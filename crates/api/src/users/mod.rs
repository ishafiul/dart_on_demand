//! Users: an admin adds them (and gets their first token); anyone signed in
//! can see who they are.

mod handlers;
pub mod model;
pub mod repo;
mod service;

pub use handlers::router;
pub use service::UserService;
