//! The workspace both boxes replicate: the store that versions its records, the stream that
//! serves them to peers, and the applier that takes a peer's.

pub mod add_workspace_devices;
pub mod adopt_workspace;
pub mod apply_workspace_records;
pub mod get_workspace_peers;
pub mod get_workspace_replication;
pub mod get_workspace_store;
pub mod join_workspace_peer;
pub mod keep_workspace_shared_ids;
pub mod leave_workspace_peer;
pub mod list_shared_workspace_records;
pub mod list_workspace_records;
pub mod open_workspace_store;
mod records;
pub mod retry_parked_workspace_records;
pub mod store;
pub mod workspace_store;
