//! Core's records in the replica module: the 14 kinds core registers, how they read from and
//! write to core's tables, and how a join matches them by name.

pub mod keep_workspace_shared_ids;
pub mod kinds;
pub mod list_shared_workspace_records;
mod records;
mod store;
pub mod workspace_store;
