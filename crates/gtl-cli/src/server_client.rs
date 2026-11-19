use gtl_client::GtlClient;
use gtl_wire::v1;

pub(crate) struct ServerClient {
    runtime: tokio::runtime::Runtime,
    client: GtlClient,
}

impl ServerClient {
    pub(crate) fn connect() -> anyhow::Result<Self> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let client = runtime.block_on(GtlClient::connect_local())?;
        Ok(Self { runtime, client })
    }

    /// Connects and reads one repository status, or returns `None` when `deadline` passes first.
    pub(crate) fn get_repository_status_within(
        request: v1::GetRepositoryStatusRequest,
        deadline: std::time::Duration,
    ) -> anyhow::Result<Option<v1::GetRepositoryStatusResponse>> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        runtime.block_on(async {
            tokio::time::timeout(deadline, async {
                let client = GtlClient::connect_local().await?;
                Ok(client.get_repository_status(request).await?)
            })
            .await
            .ok()
            .transpose()
        })
    }

    pub(crate) fn render_diff(
        &self,
        request: v1::RenderDiffRequest,
    ) -> anyhow::Result<v1::RenderDiffResponse> {
        Ok(self.runtime.block_on(self.client.render_diff(request))?)
    }

    pub(crate) fn store_diff_text(
        &self,
        text: &gtl_models::diffs::DiffText,
    ) -> anyhow::Result<v1::StoreDiffTextResponse> {
        Ok(self.runtime.block_on(self.client.store_diff_text(text))?)
    }

    pub(crate) fn render_text_diff(
        &self,
        request: v1::RenderTextDiffRequest,
    ) -> anyhow::Result<v1::RenderTextDiffResponse> {
        Ok(self
            .runtime
            .block_on(self.client.render_text_diff(request))?)
    }

    pub(crate) fn present_text_diff(
        &self,
        request: v1::PresentTextDiffRequest,
    ) -> anyhow::Result<v1::PresentTextDiffResponse> {
        Ok(self
            .runtime
            .block_on(self.client.present_text_diff(request))?)
    }

    pub(crate) fn resolve_remote_diff(
        &self,
        request: v1::ResolveRemoteDiffRequest,
    ) -> anyhow::Result<v1::ResolveRemoteDiffResponse> {
        Ok(self
            .runtime
            .block_on(self.client.resolve_remote_diff(request))?)
    }

    pub(crate) fn store_remote_diff(
        &self,
        head: v1::GitHubApiResponseHead,
        body: &[u8],
    ) -> anyhow::Result<v1::StoreRemoteDiffResponse> {
        Ok(self
            .runtime
            .block_on(self.client.store_remote_diff(head, body))?)
    }

    pub(crate) fn present_diff(
        &self,
        request: v1::PresentDiffRequest,
    ) -> anyhow::Result<v1::PresentDiffResponse> {
        Ok(self.runtime.block_on(self.client.present_diff(request))?)
    }

    pub(crate) fn present_merge_diff(
        &self,
        request: v1::PresentMergeDiffRequest,
    ) -> anyhow::Result<v1::PresentMergeDiffResponse> {
        Ok(self
            .runtime
            .block_on(self.client.present_merge_diff(request))?)
    }

    pub(crate) fn present_subrepository_diffs(
        &self,
        request: v1::PresentSubrepositoryDiffsRequest,
    ) -> anyhow::Result<v1::PresentSubrepositoryDiffsResponse> {
        Ok(self
            .runtime
            .block_on(self.client.present_subrepository_diffs(request))?)
    }

    pub(crate) fn present_project_repository_diffs(
        &self,
        request: v1::PresentProjectRepositoryDiffsRequest,
    ) -> anyhow::Result<v1::PresentProjectRepositoryDiffsResponse> {
        Ok(self
            .runtime
            .block_on(self.client.present_project_repository_diffs(request))?)
    }

    pub(crate) fn render_merge_diff(
        &self,
        request: v1::RenderMergeDiffRequest,
    ) -> anyhow::Result<v1::RenderMergeDiffResponse> {
        Ok(self
            .runtime
            .block_on(self.client.render_merge_diff(request))?)
    }

    pub(crate) fn render_subrepository_diffs(
        &self,
        request: v1::RenderSubrepositoryDiffsRequest,
    ) -> anyhow::Result<v1::RenderSubrepositoryDiffsResponse> {
        Ok(self
            .runtime
            .block_on(self.client.render_subrepository_diffs(request))?)
    }

    pub(crate) fn render_project_repository_diffs(
        &self,
        request: v1::RenderProjectRepositoryDiffsRequest,
    ) -> anyhow::Result<v1::RenderProjectRepositoryDiffsResponse> {
        Ok(self
            .runtime
            .block_on(self.client.render_project_repository_diffs(request))?)
    }

    pub(crate) fn push_project_repositories(
        &self,
        request: v1::PushProjectRepositoriesRequest,
    ) -> anyhow::Result<v1::PushProjectRepositoriesResponse> {
        Ok(self
            .runtime
            .block_on(self.client.push_project_repositories(request))?)
    }

    pub(crate) fn pull_project_repositories(
        &self,
        request: v1::PullProjectRepositoriesRequest,
    ) -> anyhow::Result<v1::PullProjectRepositoriesResponse> {
        Ok(self
            .runtime
            .block_on(self.client.pull_project_repositories(request))?)
    }

    pub(crate) fn get_project_repository_statuses(
        &self,
        request: v1::GetProjectRepositoryStatusesRequest,
    ) -> anyhow::Result<v1::GetProjectRepositoryStatusesResponse> {
        Ok(self
            .runtime
            .block_on(self.client.get_project_repository_statuses(request))?)
    }

    pub(crate) fn get_project_scope(&self) -> anyhow::Result<v1::GetProjectScopeResponse> {
        Ok(self.runtime.block_on(self.client.get_project_scope())?)
    }

    pub(crate) fn get_project_settings(
        &self,
        request: v1::GetProjectSettingsRequest,
    ) -> anyhow::Result<v1::GetProjectSettingsResponse> {
        Ok(self
            .runtime
            .block_on(self.client.get_project_settings(request))?)
    }

    pub(crate) fn update_project_settings(
        &self,
        request: v1::UpdateProjectSettingsRequest,
    ) -> anyhow::Result<v1::UpdateProjectSettingsResponse> {
        Ok(self
            .runtime
            .block_on(self.client.update_project_settings(request))?)
    }

    pub(crate) fn update_project_scope(
        &self,
        request: v1::UpdateProjectScopeRequest,
    ) -> anyhow::Result<v1::UpdateProjectScopeResponse> {
        Ok(self
            .runtime
            .block_on(self.client.update_project_scope(request))?)
    }

    pub(crate) fn plan_repository_push(
        &self,
        request: v1::PlanRepositoryPushRequest,
    ) -> anyhow::Result<v1::PlanRepositoryPushResponse> {
        Ok(self
            .runtime
            .block_on(self.client.plan_repository_push(request))?)
    }

    pub(crate) fn execute_repository_push(
        &self,
        request: v1::ExecuteRepositoryPushRequest,
    ) -> anyhow::Result<v1::ExecuteRepositoryPushResponse> {
        Ok(self
            .runtime
            .block_on(self.client.execute_repository_push(request))?)
    }

    pub(crate) fn plan_recursive_repository_push(
        &self,
        request: v1::PlanRecursiveRepositoryPushRequest,
    ) -> anyhow::Result<v1::PlanRecursiveRepositoryPushResponse> {
        Ok(self
            .runtime
            .block_on(self.client.plan_recursive_repository_push(request))?)
    }

    pub(crate) fn execute_recursive_repository_push(
        &self,
        request: v1::ExecuteRecursiveRepositoryPushRequest,
    ) -> anyhow::Result<v1::ExecuteRecursiveRepositoryPushResponse> {
        Ok(self
            .runtime
            .block_on(self.client.execute_recursive_repository_push(request))?)
    }

    pub(crate) fn get_project_repository(
        &self,
        request: v1::GetProjectRepositoryRequest,
    ) -> anyhow::Result<v1::GetProjectRepositoryResponse> {
        Ok(self
            .runtime
            .block_on(self.client.get_project_repository(request))?)
    }

    pub(crate) fn create_project(
        &self,
        request: v1::CreateProjectRequest,
    ) -> anyhow::Result<v1::CreateProjectResponse> {
        Ok(self.runtime.block_on(self.client.create_project(request))?)
    }

    pub(crate) fn pause_project(
        &self,
        request: v1::PauseProjectRequest,
    ) -> anyhow::Result<v1::PauseProjectResponse> {
        Ok(self.runtime.block_on(self.client.pause_project(request))?)
    }

    pub(crate) fn resume_project(
        &self,
        request: v1::ResumeProjectRequest,
    ) -> anyhow::Result<v1::ResumeProjectResponse> {
        Ok(self.runtime.block_on(self.client.resume_project(request))?)
    }

    pub(crate) fn pull_repository(
        &self,
        request: v1::PullRepositoryRequest,
    ) -> anyhow::Result<v1::PullRepositoryResponse> {
        Ok(self
            .runtime
            .block_on(self.client.pull_repository(request))?)
    }

    pub(crate) fn get_repository_status(
        &self,
        request: v1::GetRepositoryStatusRequest,
    ) -> anyhow::Result<v1::GetRepositoryStatusResponse> {
        Ok(self
            .runtime
            .block_on(self.client.get_repository_status(request))?)
    }

    pub(crate) fn get_worktree_statuses(
        &self,
        request: v1::GetWorktreeStatusesRequest,
    ) -> anyhow::Result<v1::GetWorktreeStatusesResponse> {
        Ok(self
            .runtime
            .block_on(self.client.get_worktree_statuses(request))?)
    }

    pub(crate) fn get_recursive_repository_statuses(
        &self,
        request: v1::GetRecursiveRepositoryStatusesRequest,
    ) -> anyhow::Result<v1::GetRecursiveRepositoryStatusesResponse> {
        Ok(self
            .runtime
            .block_on(self.client.get_recursive_repository_statuses(request))?)
    }

    pub(crate) fn get_push_confirmation_requirement(
        &self,
    ) -> anyhow::Result<v1::GetPushConfirmationRequirementResponse> {
        Ok(self
            .runtime
            .block_on(self.client.get_push_confirmation_requirement())?)
    }

    pub(crate) fn set_viewer_theme(
        &self,
        request: v1::SetViewerThemeRequest,
    ) -> anyhow::Result<v1::SetViewerThemeResponse> {
        Ok(self
            .runtime
            .block_on(self.client.set_viewer_theme(request))?)
    }

    pub(crate) fn plan_tag_bump(
        &self,
        request: v1::PlanTagBumpRequest,
    ) -> anyhow::Result<v1::PlanTagBumpResponse> {
        Ok(self.runtime.block_on(self.client.plan_tag_bump(request))?)
    }

    pub(crate) fn execute_tag_bump(
        &self,
        request: v1::ExecuteTagBumpRequest,
    ) -> anyhow::Result<v1::ExecuteTagBumpResponse> {
        Ok(self
            .runtime
            .block_on(self.client.execute_tag_bump(request))?)
    }

    pub(crate) fn list_tags(
        &self,
        request: v1::ListTagsRequest,
    ) -> anyhow::Result<v1::ListTagsResponse> {
        Ok(self.runtime.block_on(self.client.list_tags(request))?)
    }

    pub(crate) fn add_tag(&self, request: v1::AddTagRequest) -> anyhow::Result<v1::AddTagResponse> {
        Ok(self.runtime.block_on(self.client.add_tag(request))?)
    }

    pub(crate) fn push_tags(
        &self,
        request: v1::PushTagsRequest,
    ) -> anyhow::Result<v1::PushTagsResponse> {
        Ok(self.runtime.block_on(self.client.push_tags(request))?)
    }

    pub(crate) fn add_and_push_tag(
        &self,
        request: v1::AddAndPushTagRequest,
    ) -> anyhow::Result<v1::AddAndPushTagResponse> {
        Ok(self
            .runtime
            .block_on(self.client.add_and_push_tag(request))?)
    }

    pub(crate) fn label_tag(
        &self,
        request: v1::LabelTagRequest,
    ) -> anyhow::Result<v1::LabelTagResponse> {
        Ok(self.runtime.block_on(self.client.label_tag(request))?)
    }
}
