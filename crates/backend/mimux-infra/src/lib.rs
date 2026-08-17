//! Infrastructure adapters for the application database, external processes,
//! PTYs, and the local filesystem.

pub mod db;
pub mod fs;
pub mod hermetic;
pub mod managed_project_client;
pub mod multiplexer;
pub mod pty;
mod store;
pub mod tmux;

pub use store::SqliteStore;
