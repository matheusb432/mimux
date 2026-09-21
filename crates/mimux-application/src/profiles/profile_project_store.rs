use mimux_models::{ProfileId, ProjectId};

pub struct ProjectMembership {
    pub profile_id: ProfileId,
    pub position: Option<i64>,
}

#[allow(async_fn_in_trait)]
pub trait ProfileProjectStore<T>: Send + Sync {
    async fn project_count(&self, profile: ProfileId, tx: &mut T) -> anyhow::Result<Option<i64>>;
    async fn append_project(
        &self,
        profile: ProfileId,
        project: &ProjectId,
        tx: &mut T,
    ) -> anyhow::Result<()>;
    async fn project_memberships(
        &self,
        id: &ProjectId,
        tx: &mut T,
    ) -> anyhow::Result<Vec<ProjectMembership>>;
    async fn clear_project_positions(&self, id: &ProjectId, tx: &mut T) -> anyhow::Result<()>;
    async fn compact_project_positions_after(
        &self,
        profile: ProfileId,
        position: i64,
        tx: &mut T,
    ) -> anyhow::Result<()>;
    async fn append_project_positions(&self, id: &ProjectId, tx: &mut T) -> anyhow::Result<()>;
}
