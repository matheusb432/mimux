use std::sync::Arc;

use pwf_application::{ports::project_catalogue::ProjectCatalogue, task::task_claims::TaskClaims};
use pwf_infra::{
    clock::LocalClock, obsidian::ObsidianStore, session::LocalProjectDirectoryClient,
    task_group_store::SqliteTaskGroupStore, task_grouping_advisor::ClaudeTaskGroupingAdvisor,
    task_search_ranker::ConfiguredTaskSearchRanker, task_source_file::LocalTaskSourceFileReader,
    user_settings::TomlSettingsStore,
};
use pwf_models::{fleet::Fleet, project::HomeDirectory};
use sqlx::SqlitePool;
use tokio::sync::watch;

/// How long a box other than the fleet's conflict resolver leaves a task conflict copy to the
/// resolver before resolving it itself.
pub(crate) const CONFLICT_COPY_GRACE: std::time::Duration = std::time::Duration::from_mins(2);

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
    /// This box and the peers the replica layer replicates the module with.
    pub(crate) fleet: watch::Receiver<Fleet>,
    pub(crate) conflict_copy_grace: std::time::Duration,
    /// Wakes after each registry write, so the replica layer serves it to peers at once.
    pub(crate) registry_changed: Arc<tokio::sync::Notify>,
    /// Advances after each grant or release of this box's own claims.
    pub(crate) local_claims_revision: Arc<watch::Sender<u64>>,
}

impl AppState {
    /// Changes how often idle change streams send heartbeats.
    #[must_use]
    pub fn with_task_change_heartbeat(mut self, interval: std::time::Duration) -> Self {
        self.task_change_hub = crate::task_changes::TaskChangeHub::new(interval);
        self
    }

    /// Places this box in `fleet` in place of the one it started with.
    #[must_use]
    pub fn with_fleet(mut self, fleet: watch::Receiver<Fleet>) -> Self {
        self.fleet = fleet;
        self
    }

    /// Changes how long a box other than the fleet's conflict resolver waits for it.
    #[must_use]
    pub fn with_conflict_copy_grace(mut self, grace: std::time::Duration) -> Self {
        self.conflict_copy_grace = grace;
        self
    }

    /// Composes the module over the test catalogue kept in `pool`, for tests.
    #[cfg(test)]
    fn with_test_catalogue(
        pool: SqlitePool,
        home: HomeDirectory,
        user_settings: TomlSettingsStore,
        fleet: watch::Receiver<Fleet>,
    ) -> Self {
        let catalogue = pwf_infra::project_catalogue_fake::FakeProjectCatalogue::new(pool.clone());
        Self::new(pool, home, user_settings, fleet, Arc::new(catalogue))
    }

    /// Composes the module over `pool`'s tasks tables and `catalogue`'s projects.
    #[must_use]
    pub fn new(
        pool: SqlitePool,
        home: HomeDirectory,
        user_settings: TomlSettingsStore,
        fleet: watch::Receiver<Fleet>,
        catalogue: Arc<dyn ProjectCatalogue>,
    ) -> Self {
        let registry_changed = Arc::new(tokio::sync::Notify::new());
        let projects = pwf_infra::project_store::SqliteProjectStore::new(
            pool.clone(),
            catalogue,
            home.clone(),
        )
        .with_change_notifier(Arc::clone(&registry_changed));
        let local_claims_revision = Arc::new(watch::channel(0_u64).0);
        let task_claims = TaskClaims::with_local_change_listener({
            let local_claims_revision = Arc::clone(&local_claims_revision);
            move || {
                local_claims_revision.send_modify(|revision| *revision = revision.wrapping_add(1));
            }
        });
        Self {
            fleet,
            conflict_copy_grace: CONFLICT_COPY_GRACE,
            local_claims_revision,
            task_claims: Arc::new(task_claims),
            confirmation_streams: crate::services::ConfirmationStreams::default(),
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

/// Composes the module over a fresh database with every module's catalog, the test catalogue,
/// and a settings file in `root`, as this box alone, for tests.
#[cfg(test)]
pub(crate) async fn test_state(root: &std::path::Path) -> anyhow::Result<AppState> {
    let database = root.join("pwf.sqlite3");
    let pool = pwf_infra::database::build_pool(&database).await?;
    pwf_infra::database::migrate_database(&pool).await?;
    pool.close().await;
    let box_name = pwf_models::change::BoxName::try_new("test")?;
    Ok(AppState::with_test_catalogue(
        pwf_infra::database::build_pool(&database).await?,
        HomeDirectory::new(root.to_path_buf()),
        TomlSettingsStore::new(Some(root.join("config.toml"))),
        watch::channel(Fleet::standalone(box_name)).1,
    ))
}
