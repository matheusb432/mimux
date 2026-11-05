use crate::{
    agents::agent_thread_store::{AgentThreadReadStore, AgentThreadWriteStore},
    profile_terminal_tabs::project_terminal_tab_store::ProjectTerminalTabStore,
    profiles::profile_project_store::ProfileProjectStore,
    projects::project_store::{ProjectReadStore, ProjectWriteStore},
    terminal_layouts::terminal_layout_store::TerminalLayoutStore,
};

/// One database and its shared caches. Only interactors request transaction boundaries.
#[allow(async_fn_in_trait)]
pub trait AppDb: Send + Sync + Sized + 'static {
    type Transaction: AppDbTransaction;
    type Projects: ProjectReadStore<Self> + ProjectWriteStore<Self::Transaction>;
    type Profiles: ProfileProjectStore<Self::Transaction>;
    type TerminalTabs: ProjectTerminalTabStore<Self::Transaction>;
    type TerminalLayouts: TerminalLayoutStore<Self::Transaction>;
    type AgentThreads: AgentThreadReadStore<Self> + AgentThreadWriteStore<Self::Transaction>;

    async fn begin_write(&self) -> anyhow::Result<Self::Transaction>;
    fn projects(&self) -> Self::Projects;
    fn profiles(&self) -> Self::Profiles;
    fn terminal_tabs(&self) -> Self::TerminalTabs;
    fn terminal_layouts(&self) -> Self::TerminalLayouts;
    fn agent_threads(&self) -> Self::AgentThreads;
}

/// Commit completion includes cache invalidation, but never waits for cache refetching.
/// Dropping an uncommitted transaction rolls back its database changes.
#[allow(async_fn_in_trait)]
pub trait AppDbTransaction: Send {
    async fn commit(self) -> anyhow::Result<()>;
    async fn rollback(self) -> anyhow::Result<()>;
}
