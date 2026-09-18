use mimux_models::{ProjectId, ProjectMuxSessionName};

#[allow(async_fn_in_trait)]
pub trait ProjectTerminalTabStore<T>: Send + Sync {
    async fn close_for_project(&self, id: &ProjectId, tx: &mut T) -> anyhow::Result<()>;
    async fn close_for_project_rename(
        &self,
        id: &ProjectId,
        name: &ProjectMuxSessionName,
        tx: &mut T,
    ) -> anyhow::Result<()>;
}
