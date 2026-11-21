//! The replica module's values: what names a box and a record, how records are versioned and
//! ordered, and what travels between boxes. Modules register record kinds named
//! `<module>.<kind>` and replicate their records through these envelopes.

mod clock;
mod kind;
mod machine;
mod peer;
mod presence;
mod record;
mod refusal;
mod sequence;
mod session;

pub use clock::{REPLICA_CLOCK_LEAD_MAX, ReplicaHlc, ReplicaVersion};
pub use kind::{RecordKindMerge, RecordKindSpec};
pub use machine::{MachineName, RemoteHost, RemoteHostError};
pub use peer::ReplicaPeerState;
pub use presence::{
    PRESENCE_ENTRIES_MAX, PRESENCE_ENTRY_BYTES_MAX, PresenceEntry, PresenceError, PresenceList,
};
pub use record::{
    EncodedRecordValue, RECORD_KEY_BYTES_MAX, RECORD_KIND_NAME_BYTES_MAX, RecordEnvelope,
    RecordKey, RecordKindName, RecordName, RecordNameError, RecordPage, RecordPageError,
    ReplicaModuleName,
};
pub use refusal::ReplicaApplyRefusal;
pub use sequence::{
    REPLICA_FORMAT, ReplicaAnnouncement, ReplicaCursor, ReplicaFormat, ReplicaStoreIncarnation,
    ReplicaSyncRevision,
};
pub use session::SESSION_TASKS_MAX;
