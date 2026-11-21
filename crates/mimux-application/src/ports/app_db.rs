use crate::{
    agents::agent_thread_store::{AgentThreadReadStore, AgentThreadWriteStore},
    profile_terminal_tabs::project_terminal_tab_store::ProjectTerminalTabStore,
    profiles::profile_project_store::ProfileProjectStore,
    projects::project_store::{ProjectReadStore, ProjectWriteStore},
    terminal_layouts::terminal_layout_store::TerminalLayoutStore,
    workspace::workspace_store::WorkspaceStore,
};

/// One database and its shared caches. Only interactors request transaction boundaries.
#[allow(async_fn_in_trait)]
pub trait AppDb: Send + Sync + Sized + 'static {
    type Transaction: AppDbTransaction;
    type ReadTransaction: AppDbReadTransaction;
    type Projects: ProjectReadStore<Self> + ProjectWriteStore<Self::Transaction>;
    type Profiles: ProfileProjectStore<Self::Transaction>;
    type TerminalTabs: ProjectTerminalTabStore<Self::Transaction>;
    type TerminalLayouts: TerminalLayoutStore<Self::Transaction>;
    type AgentThreads: AgentThreadReadStore<Self::ReadTransaction>
        + AgentThreadWriteStore<Self::Transaction>;
    type Workspace: WorkspaceStore<Self::Transaction>;

    async fn begin_write(&self) -> anyhow::Result<Self::Transaction>;
    /// Starts a read that sees one state of the database without waiting for writers.
    async fn begin_read(&self) -> anyhow::Result<Self::ReadTransaction>;
    fn projects(&self) -> Self::Projects;
    fn profiles(&self) -> Self::Profiles;
    fn terminal_tabs(&self) -> Self::TerminalTabs;
    fn terminal_layouts(&self) -> Self::TerminalLayouts;
    fn agent_threads(&self) -> Self::AgentThreads;
    fn workspace(&self) -> Self::Workspace;
}

/// Commit completion includes cache invalidation, but never waits for cache refetching.
/// Dropping an uncommitted transaction rolls back its database changes.
#[allow(async_fn_in_trait)]
pub trait AppDbTransaction: Send {
    async fn commit(self) -> anyhow::Result<()>;
    async fn rollback(self) -> anyhow::Result<()>;
    /// Marks a point the transaction can return to, undoing only what follows it.
    async fn savepoint(&mut self) -> anyhow::Result<()>;
    /// Keeps what followed the last savepoint.
    async fn release_savepoint(&mut self) -> anyhow::Result<()>;
    /// Undoes what followed the last savepoint and releases it.
    async fn rollback_to_savepoint(&mut self) -> anyhow::Result<()>;
}

/// A read that sees the database as it was at its first statement. Dropping it ends it too.
#[allow(async_fn_in_trait)]
pub trait AppDbReadTransaction: Send {
    async fn end(self) -> anyhow::Result<()>;
}
