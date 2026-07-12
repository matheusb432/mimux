//! Hook-fed Claude Code session tracking: the tracked-agent record, the store
//! aggregate, and its pure state transitions. Persistence lives behind the
//! `application` layer's `AgentsRepo` port.

mod record;
mod store;

pub use record::{AgentRecord, AgentStatus};
pub use store::{
    AgentsStore, RETENTION, apply_identity, apply_session_end, apply_session_start, apply_stop,
    prune_ended, reconcile_with_live,
};
