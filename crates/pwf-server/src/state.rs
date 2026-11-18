use std::sync::Arc;

use anyhow::Context as _;
use pwf_infra::{
    clock::LocalClock, obsidian::ObsidianStore, project_store::replica::SqliteReplicaStore,
    session::LocalProjectDirectoryClient, task_group_store::SqliteTaskGroupStore,
    task_grouping_advisor::ClaudeTaskGroupingAdvisor,
    task_search_ranker::ConfiguredTaskSearchRanker, task_source_file::LocalTaskSourceFileReader,
    user_settings::TomlSettingsStore,
};
use pwf_models::{project::HomeDirectory, replication::ReplicationConfig};
use sqlx::SqlitePool;

use crate::replication::{ReplicaHub, ReplicationTiming};

/// Cloneable composition shared by stateless gRPC service adapters.
#[derive(Clone)]
pub struct AppState {
    #[cfg(test)]
    pub(crate) pool: SqlitePool,
    pub(crate) projects: pwf_infra::project_store::SqliteProjectStore,
    pub(crate) home: HomeDirectory,
    pub(crate) store: ObsidianStore,
    pub(crate) clock: LocalClock,
    pub(crate) project_directory: LocalProjectDirectoryClient,
    pub(crate) task_imports: Arc<tokio::sync::Semaphore>,
    pub(crate) task_source_files: LocalTaskSourceFileReader,
    pub(crate) user_settings: TomlSettingsStore,
    pub(crate) search_ranker: ConfiguredTaskSearchRanker,
    pub(crate) search_cache: Arc<pwf_application::task::search_tasks::TaskSearchCache>,
    pub(crate) mutations: Arc<tokio::sync::Mutex<()>>,
    pub(crate) task_changes: pwf_infra::task_change_log::SqliteTaskChangeLog,
    pub(crate) task_groups: SqliteTaskGroupStore,
    pub(crate) grouping_advisor: ClaudeTaskGroupingAdvisor,
    pub(crate) task_change_hub: crate::task_changes::TaskChangeHub,
    /// Wakes the task-file worker after registry changes that add or move task directories.
    pub(crate) task_directories_changed: Arc<tokio::sync::Notify>,
    pub(crate) task_list_snapshots: Arc<pwf_application::task::list_tasks::ListTasksSnapshots>,
    pub(crate) task_claims: Arc<pwf_application::task::task_claims::TaskClaims>,
    pub(crate) confirmation_streams: crate::services::ConfirmationStreams,
    pub(crate) session_setups: Arc<pwf_application::task::session::session_setups::SessionSetups>,
    /// This box's place in its replication fleet; `None` serves standalone.
    pub(crate) replication: Option<Arc<ReplicationConfig>>,
    pub(crate) replication_timing: ReplicationTiming,
    pub(crate) replica: SqliteReplicaStore,
    pub(crate) replica_hub: ReplicaHub,
    /// Wakes replication after registry writes so that it versions them at once.
    pub(crate) registry_changed: Arc<tokio::sync::Notify>,
}

impl AppState {
    pub async fn from_environment() -> anyhow::Result<Self> {
        let path = pwf_infra::database::database_path()
            .context("resolving the PWF project database path")?;
        pwf_migrator::run(&path)
            .await
            .with_context(|| format!("migrating the PWF project database {}", path.display()))?;
        let pool = pwf_infra::database::build_pool(&path)
            .await
            .with_context(|| format!("opening the PWF project database {}", path.display()))?;
        let home = directories::BaseDirs::new()
            .map(|directories| HomeDirectory::new(directories.home_dir().to_path_buf()))
            .context("resolving the home directory for managed projects")?;
        let state = Self::new(pool, home, TomlSettingsStore::from_environment());
        let state = match crate::replication::load_config() {
            Some(config) => state.with_replication(config),
            None => state,
        };
        Ok(state)
    }

    /// Joins this box to its replication fleet: versions its writes under its box name and
    /// follows each peer.
    #[must_use]
    pub fn with_replication(mut self, config: ReplicationConfig) -> Self {
        self.replica = SqliteReplicaStore::new(
            self.projects.clone(),
            self.home.clone(),
            Some(config.box_name().clone()),
        );
        self.replication = Some(Arc::new(config));
        self
    }

    /// Changes replication's retry, pull, and heartbeat intervals.
    #[must_use]
    pub fn with_replication_timing(mut self, timing: ReplicationTiming) -> Self {
        self.replica_hub = self.replica_hub.with_heartbeat(timing.heartbeat);
        self.replication_timing = timing;
        self
    }

    /// Changes how often idle change streams send heartbeats.
    #[must_use]
    pub fn with_task_change_heartbeat(mut self, interval: std::time::Duration) -> Self {
        self.task_change_hub = crate::task_changes::TaskChangeHub::new(interval);
        self
    }

    #[must_use]
    pub fn new(pool: SqlitePool, home: HomeDirectory, user_settings: TomlSettingsStore) -> Self {
        let registry_changed = Arc::new(tokio::sync::Notify::new());
        let projects = pwf_infra::project_store::SqliteProjectStore::new(pool.clone())
            .with_change_notifier(Arc::clone(&registry_changed));
        let timing = ReplicationTiming::default();
        let replica_hub = ReplicaHub::new(timing.heartbeat);
        Self {
            replica: SqliteReplicaStore::new(projects.clone(), home.clone(), None),
            replication: None,
            task_claims: replica_hub.task_claims(),
            confirmation_streams: crate::services::ConfirmationStreams::default(),
            replica_hub,
            replication_timing: timing,
            store: ObsidianStore::with_watched_tasks(home.clone()),
            #[cfg(test)]
            pool: pool.clone(),
            task_changes: pwf_infra::task_change_log::SqliteTaskChangeLog::new(pool.clone()),
            task_groups: SqliteTaskGroupStore::new(pool)
                .with_change_notifier(Arc::clone(&registry_changed)),
            registry_changed,
            grouping_advisor: ClaudeTaskGroupingAdvisor::default(),
            task_change_hub: crate::task_changes::TaskChangeHub::new(
                crate::task_changes::HEARTBEAT_INTERVAL,
            ),
            task_directories_changed: Arc::default(),
            projects,
            home,
            clock: LocalClock,
            project_directory: LocalProjectDirectoryClient,
            task_imports: Arc::new(tokio::sync::Semaphore::new(4)),
            task_source_files: LocalTaskSourceFileReader,
            user_settings,
            search_ranker: ConfiguredTaskSearchRanker::default(),
            search_cache: Arc::default(),
            mutations: Arc::new(tokio::sync::Mutex::new(())),
            task_list_snapshots: Arc::default(),
            session_setups: Arc::default(),
        }
    }
}
