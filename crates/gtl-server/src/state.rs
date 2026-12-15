use std::{
    path::Path,
    sync::{Arc, Mutex},
};

use anyhow::Context as _;
use gtl_infra::{
    app_state::SqliteAppState,
    artifact_store::StoreArtifacts,
    artifacts::ArtifactRenderer,
    clock::SystemClock,
    file_system::LocalFileSystemClient,
    git_client::{HybridGitClient, status_workers::StatusWorkers},
    project_repository_client::ProjectRepositoryClient,
    text_editor::GitTextEditorClient,
    user_config::TomlSettingsStore,
};

#[derive(Clone)]
pub(crate) struct AppState {
    pub(crate) data_root: std::path::PathBuf,
    /// Shows the diff tabs `gtl diff` opens; absent, a diff renders an artifact instead.
    pub(crate) diff_window: Option<crate::DiffWindowCommand>,
    pub(crate) diff_text_uploads: Arc<tokio::sync::Semaphore>,
    pub(crate) viewer_push_operations: Arc<gtl_application::viewer::push::ViewerPushOperations>,
    pub(crate) viewer_push_requests: Arc<tokio::sync::Semaphore>,
    pub(crate) viewer_push_workers: Arc<tokio::sync::Semaphore>,
    pub(crate) viewer_file_filter_requests: Arc<tokio::sync::Semaphore>,
    pub(crate) viewer_review_requests: Arc<tokio::sync::Semaphore>,
    pub(crate) git: HybridGitClient,
    pub(crate) project_statuses: crate::project_statuses::ProjectStatusMonitor,
    pub(crate) worktree_statuses: crate::worktree_statuses::WorktreeStatusCache,
    pub(crate) project_branches: crate::project_branches::ProjectBranchesHub,
    pub(crate) peer_checkouts: gtl_application::ports::SharedPeerCheckouts,
    pub(crate) project_branch_watches: Arc<tokio::sync::Semaphore>,
    pub(crate) artifacts: StoreArtifacts,
    pub(crate) renderer: ArtifactRenderer,
    pub(crate) clock: SystemClock,
    pub(crate) projects: ProjectRepositoryClient,
    pub(crate) database: SqliteAppState,
    pub(crate) user_settings: TomlSettingsStore,
    pub(crate) file_system: LocalFileSystemClient,
    pub(crate) text_editor: GitTextEditorClient,
    pub(crate) viewer: gtl_application::viewer::ViewerState,
    pub(crate) viewer_row_streams: ViewerWorkRequests,
    pub(crate) viewer_row_sessions: Arc<tokio::sync::Semaphore>,
    pub(crate) viewer_row_workers: Arc<tokio::sync::Semaphore>,
    pub(crate) viewer_searches: ViewerWorkRequests,
    pub(crate) viewer_project_status_requests: Arc<tokio::sync::Semaphore>,
    pub(crate) viewer_project_status_workers: Arc<tokio::sync::Semaphore>,
    pub(crate) viewer_project_index_requests: Arc<tokio::sync::Semaphore>,
    pub(crate) viewer_project_watch_requests: Arc<tokio::sync::Semaphore>,
    pub(crate) live_refresh_permits: Arc<tokio::sync::Semaphore>,
}

impl AppState {
    /// Starts the module's state on `database`, with gtl's data root holding its files.
    pub(crate) fn open(
        database: SqliteAppState,
        data_root: &Path,
        user_settings: TomlSettingsStore,
        box_sync: crate::project_branches::GitBoxSync,
    ) -> anyhow::Result<Self> {
        let status_workers = StatusWorkers::start().context("starting status workers")?;
        Ok(Self {
            data_root: data_root.to_path_buf(),
            diff_window: None,
            diff_text_uploads: Arc::new(tokio::sync::Semaphore::new(
                gtl_wire::diff_text::UPLOADS_CONCURRENT_MAX,
            )),
            viewer_push_operations: Arc::default(),
            viewer_push_requests: Arc::new(tokio::sync::Semaphore::new(4)),
            viewer_push_workers: Arc::new(tokio::sync::Semaphore::new(4)),
            viewer_file_filter_requests: Arc::new(tokio::sync::Semaphore::new(1)),
            viewer_review_requests: Arc::new(tokio::sync::Semaphore::new(8)),
            git: HybridGitClient,
            project_statuses: crate::project_statuses::ProjectStatusMonitor::start(
                HybridGitClient,
                status_workers.clone(),
                database.clone(),
            )
            .context("starting the project status monitor")?,
            worktree_statuses: crate::worktree_statuses::WorktreeStatusCache::start(
                status_workers,
                database.clone(),
            )
            .context("starting the worktree status cache")?,
            project_branches: crate::project_branches::ProjectBranchesHub::new(
                box_sync.peers,
                box_sync.box_sync_default,
                box_sync.periodic_fetch,
            ),
            peer_checkouts: box_sync.peer_checkouts,
            project_branch_watches: Arc::new(tokio::sync::Semaphore::new(16)),
            artifacts: StoreArtifacts,
            renderer: ArtifactRenderer,
            clock: SystemClock,
            projects: ProjectRepositoryClient::new(database.clone()),
            database,
            user_settings,
            file_system: LocalFileSystemClient,
            text_editor: GitTextEditorClient,
            viewer: gtl_application::viewer::ViewerState::new(),
            viewer_row_streams: ViewerWorkRequests::default(),
            viewer_row_workers: Arc::new(tokio::sync::Semaphore::new(
                gtl_wire::viewer::VIEWER_ROW_SESSIONS_MAX,
            )),
            viewer_row_sessions: Arc::new(tokio::sync::Semaphore::new(
                gtl_wire::viewer::VIEWER_ROW_SESSIONS_MAX,
            )),
            viewer_searches: ViewerWorkRequests::default(),
            viewer_project_status_requests: Arc::new(tokio::sync::Semaphore::new(100)),
            viewer_project_status_workers: Arc::new(tokio::sync::Semaphore::new(4)),
            viewer_project_index_requests: Arc::new(tokio::sync::Semaphore::new(1)),
            viewer_project_watch_requests: Arc::new(tokio::sync::Semaphore::new(2)),
            live_refresh_permits: Arc::new(tokio::sync::Semaphore::new(1)),
        })
    }
}

#[derive(Clone, Default)]
pub(crate) struct ViewerWorkRequests {
    current: Arc<Mutex<Option<gtl_application::viewer::rows::ViewerWorkCancellation>>>,
}

impl ViewerWorkRequests {
    pub(crate) fn current_stream(
        &self,
    ) -> Result<gtl_application::viewer::rows::ViewerWorkCancellation, ViewerWorkStateError> {
        Ok(self
            .current
            .lock()
            .map_err(|_| ViewerWorkStateError)?
            .get_or_insert_default()
            .clone())
    }

    pub(crate) fn start_stream(
        &self,
    ) -> Result<gtl_application::viewer::rows::ViewerWorkCancellation, ViewerWorkStateError> {
        let cancellation = gtl_application::viewer::rows::ViewerWorkCancellation::default();
        let previous = self
            .current
            .lock()
            .map_err(|_| ViewerWorkStateError)?
            .replace(cancellation.clone());
        if let Some(previous) = previous {
            previous.cancel();
        }
        Ok(cancellation)
    }

    pub(crate) fn cancel_current_stream(&self) -> Result<(), ViewerWorkStateError> {
        let previous = self
            .current
            .lock()
            .map_err(|_| ViewerWorkStateError)?
            .take();
        if let Some(previous) = previous {
            previous.cancel();
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("viewer work state lock is poisoned")]
pub(crate) struct ViewerWorkStateError;

impl gtl_models::failure::Classified for ViewerWorkStateError {
    fn classify(&self) -> gtl_models::failure::Classification {
        gtl_models::failure::Classification::Private(gtl_models::failure::ErrorClass::Internal)
    }
}

#[cfg(test)]
mod tests {
    use super::ViewerWorkRequests;

    #[test]
    fn starting_a_row_stream_cancels_the_previous_worker() {
        let streams = ViewerWorkRequests::default();
        let first = streams.start_stream().unwrap();
        let second = streams.start_stream().unwrap();
        assert!(first.is_cancelled());
        assert!(!second.is_cancelled());
    }

    #[test]
    fn settings_change_cancels_the_current_row_worker() {
        let streams = ViewerWorkRequests::default();
        let stream = streams.start_stream().unwrap();
        streams.cancel_current_stream().unwrap();
        assert!(stream.is_cancelled());
    }
}
