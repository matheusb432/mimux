//! The git module's `SQLite` app state in the application database, and its connection policy.

pub mod legacy_import;
mod state;

pub use state::SqliteAppState;
