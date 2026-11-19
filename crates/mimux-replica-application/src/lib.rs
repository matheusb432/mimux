//! The replica module's operations, which replicate every module's records between joined
//! boxes: applying a peer's page newest-wins with parking and retry, listing the change sequence
//! a stream serves, opening the store, and planning and adopting a join. Modules take part
//! through [`ports::RecordKinds`].

pub mod add_union_records;
pub mod adopt_replica_records;
pub mod apply_replica_records;
pub mod combined_kinds;
pub mod get_replica_peers;
pub mod get_replica_report;
pub mod get_replica_store;
pub mod join_replica_peer;
mod kind_order;
pub mod leave_replica_peer;
pub mod list_replica_records;
pub mod open_replica_store;
pub mod plan_replica_join;
pub mod ports;
pub mod retry_parked_replica_records;
