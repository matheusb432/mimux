//! What the agent thread store keeps of each thread, its review, and this host's identity.

use mimux_models::agents::{
    AgentClosedThreadsCursor, AgentHostName, AgentStoreIncarnation, AgentSyncCursor,
    AgentSyncRevision, AgentThread, AgentThreadKey, AgentThreadOwnership, AgentThreadReview,
    AgentThreadSearch, AgentTime,
};

/// This database's host, its incarnation, and the last sync revision its own rows took.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentStoreIdentity {
    pub host: AgentHostName,
    pub incarnation: AgentStoreIncarnation,
    pub sync_rev: AgentSyncRevision,
}

/// A stored thread and the review that decides it, if one does.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StoredAgentThread {
    pub thread: AgentThread,
    pub review: Option<AgentThreadReview>,
}

/// A stored thread that counts as closed, and the instant it closed, which orders closed threads.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ClosedAgentThread {
    pub stored: StoredAgentThread,
    pub closed_at: AgentTime,
}

/// One of a host's own stored rows within a range of its sync revisions.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OwnAgentRow<Row> {
    pub sync_rev: AgentSyncRevision,
    pub row: Row,
}

/// A review a host wrote, and the thread it decides.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WrittenAgentReview {
    pub key: AgentThreadKey,
    pub review: AgentThreadReview,
}

/// A range of a host's sync revisions, after one and through another.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AgentSyncRevisionRange {
    pub after: AgentSyncRevision,
    pub through: AgentSyncRevision,
}

/// Methods read within the supplied read transaction and never end it.
#[allow(async_fn_in_trait)]
pub trait AgentThreadReadStore<Read>: Send + Sync {
    /// The threads `owner` holds that have not ended, at most `limit`, most recently active
    /// first.
    async fn own_live_threads(
        &self,
        owner: &AgentHostName,
        limit: usize,
        read: &mut Read,
    ) -> anyhow::Result<Vec<AgentThread>>;

    async fn thread(
        &self,
        key: &AgentThreadKey,
        read: &mut Read,
    ) -> anyhow::Result<Option<StoredAgentThread>>;

    /// The threads `owner` holds at sync revisions within `range`, at most `limit`, in revision
    /// order.
    async fn own_threads(
        &self,
        owner: &AgentHostName,
        range: AgentSyncRevisionRange,
        limit: usize,
        read: &mut Read,
    ) -> anyhow::Result<Vec<OwnAgentRow<AgentThread>>>;

    /// The reviews `author` wrote at sync revisions within `range`, at most `limit`, in revision
    /// order.
    async fn own_reviews(
        &self,
        author: &AgentHostName,
        range: AgentSyncRevisionRange,
        limit: usize,
        read: &mut Read,
    ) -> anyhow::Result<Vec<OwnAgentRow<WrittenAgentReview>>>;

    /// How far this host pulled `peer`'s rows, if it ever did.
    async fn sync_peer(
        &self,
        peer: &AgentHostName,
        read: &mut Read,
    ) -> anyhow::Result<Option<AgentSyncCursor>>;

    /// The threads that do not count as closed at `now`, most recently active first, at most
    /// `limit`.
    async fn unclosed_threads(
        &self,
        now: AgentTime,
        limit: usize,
        read: &mut Read,
    ) -> anyhow::Result<Vec<StoredAgentThread>>;

    /// The threads that count as closed at `now` and match `search`, latest closed first, then
    /// by key, after `after` in that order, at most `limit`.
    async fn closed_threads(
        &self,
        now: AgentTime,
        search: Option<&AgentThreadSearch>,
        after: Option<&AgentClosedThreadsCursor>,
        limit: usize,
        read: &mut Read,
    ) -> anyhow::Result<Vec<ClosedAgentThread>>;

    /// Whether `owner` holds a thread that counts as closed after `after` in the closed threads'
    /// order, which names a thread closed by now.
    async fn holds_closed_after(
        &self,
        owner: &AgentHostName,
        after: &AgentClosedThreadsCursor,
        read: &mut Read,
    ) -> anyhow::Result<bool>;

    /// The next instant after `now` at which a thread counts as closed while nothing new
    /// happens to it.
    async fn next_settles_at(
        &self,
        now: AgentTime,
        read: &mut Read,
    ) -> anyhow::Result<Option<AgentTime>>;
}

/// Methods execute within the supplied transaction and never control its lifecycle.
#[allow(async_fn_in_trait)]
pub trait AgentThreadWriteStore<T>: Send + Sync {
    async fn identity(&self, tx: &mut T) -> anyhow::Result<Option<AgentStoreIdentity>>;

    async fn put_identity(&self, identity: &AgentStoreIdentity, tx: &mut T) -> anyhow::Result<()>;

    /// The highest sync revision among the threads `owner` holds and the reviews it wrote, or
    /// zero without any.
    async fn sync_rev_max(
        &self,
        owner: &AgentHostName,
        tx: &mut T,
    ) -> anyhow::Result<AgentSyncRevision>;

    /// The threads `owner` holds, with their reviews, at most `limit`, in sync revision order.
    async fn held_threads_of_owner(
        &self,
        owner: &AgentHostName,
        limit: usize,
        tx: &mut T,
    ) -> anyhow::Result<Vec<StoredAgentThread>>;

    /// The reviews `author` wrote, at most `limit`, in sync revision order.
    async fn held_reviews_of_author(
        &self,
        author: &AgentHostName,
        limit: usize,
        tx: &mut T,
    ) -> anyhow::Result<Vec<WrittenAgentReview>>;

    async fn review(
        &self,
        key: &AgentThreadKey,
        tx: &mut T,
    ) -> anyhow::Result<Option<AgentThreadReview>>;

    async fn held_thread(
        &self,
        key: &AgentThreadKey,
        tx: &mut T,
    ) -> anyhow::Result<Option<AgentThread>>;

    async fn thread_ownership(
        &self,
        key: &AgentThreadKey,
        tx: &mut T,
    ) -> anyhow::Result<Option<AgentThreadOwnership>>;

    /// Sets the instant a stored thread counts as closed, as a review changes it, keeping its
    /// owner's sync revision.
    async fn put_settles_at(
        &self,
        key: &AgentThreadKey,
        settles_at: Option<AgentTime>,
        tx: &mut T,
    ) -> anyhow::Result<()>;

    /// Records that this host holds every row of `peer` through `cursor`, as of `synced_at`.
    async fn put_sync_peer(
        &self,
        peer: &AgentHostName,
        cursor: AgentSyncCursor,
        synced_at: AgentTime,
        tx: &mut T,
    ) -> anyhow::Result<()>;

    /// Stores `thread` as its owner's row at `sync_rev`, the owner's revision of it, with the
    /// instant it counts as closed.
    async fn put_thread(
        &self,
        thread: &AgentThread,
        settles_at: Option<AgentTime>,
        sync_rev: AgentSyncRevision,
        tx: &mut T,
    ) -> anyhow::Result<()>;

    /// Stores `review` as the thread's review, at its author's `sync_rev`.
    async fn put_review(
        &self,
        key: &AgentThreadKey,
        review: &AgentThreadReview,
        sync_rev: AgentSyncRevision,
        tx: &mut T,
    ) -> anyhow::Result<()>;
}
