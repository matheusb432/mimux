/// How a box replicates a peer it joined.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WorkspacePeerState {
    /// Not reached since this server started.
    Pending,
    /// Connected: the peer's records arrive as it commits them.
    Synced,
    /// Why the peer cannot be reached now.
    Unreachable(String),
    /// The peer's Mimux predates workspace replication; it is pulled once upgraded.
    Unsupported(String),
    /// Why this box refuses the peer's records, until the peer or this box changes.
    Refused(String),
}
