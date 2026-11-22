use std::{
    future::Future,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::Context as _;
use gtl_application::{
    ports::SharedProjectCatalogue,
    projects::import_config_project_settings::{self, ImportConfigProjectSettingsOk},
};
use gtl_infra::{
    app_state::{
        SqliteAppState,
        legacy_import::{LegacyImport, import_legacy_database},
    },
    user_config::TomlSettingsStore,
};
use gtl_local_transport::LocalListener;

use crate::{
    DiffWindowCommand,
    project_branches::{GitBoxSync, ProjectBranchesTasks},
    server,
    state::AppState,
    viewer_runtime,
};

const SHUTDOWN_GRACE_PERIOD: Duration = Duration::from_secs(10);

/// The gRPC services the module serves, without health and reflection.
pub const SERVICE_NAMES: [&str; 7] = server::NATIVE_APPLICATION_SERVICE_NAMES;

/// Where the git module reads and edits gtl's `config.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GitSettings {
    /// gtl's usual file: `GIT_TOOLS_CONFIG`, else `git-tools/config.toml` in the user's
    /// configuration directory.
    User,
    /// A file of the caller's own, as a hermetic server keeps beside its data.
    File(PathBuf),
}

impl GitSettings {
    /// The settings file, unless gtl's usual one cannot be resolved for lack of a home directory.
    #[must_use]
    pub fn path(&self) -> Option<PathBuf> {
        match self {
            Self::User => TomlSettingsStore::from_environment()
                .path()
                .map(Path::to_path_buf),
            Self::File(path) => Some(path.clone()),
        }
    }

    fn store(self) -> TomlSettingsStore {
        match self {
            Self::User => TomlSettingsStore::from_environment(),
            Self::File(path) => TomlSettingsStore::new(Some(path)),
        }
    }
}

/// The started git module: its state, status watches and saved viewer tabs.
pub struct GitModule {
    pub(crate) state: AppState,
    tab_saving: viewer_runtime::ViewerTabSaving,
    branch_tasks: ProjectBranchesTasks,
    legacy_import: LegacyImport,
}

impl GitModule {
    /// Starts the module on the application database at `database_path`, whose git catalog is
    /// applied, for the projects `catalogue` lists, with gtl's data root holding its artifacts,
    /// diffs and the legacy `gtl.db` this start imports. Branches are compared with `origin` and
    /// with the remotes named after `box_sync`'s peers, the other boxes, whose checkouts the box
    /// sync reaches through its adapter. `diff_window` shows the diffs `gtl diff` opens; without it
    /// they render as artifacts.
    ///
    /// The first start after the module's settings moved out of config.toml imports its
    /// `[[projects]]` entries into the git projects' settings; gtl ignores them from then on.
    ///
    /// The caller owns gtl's local endpoint, so no legacy gtl-server writes `gtl.db` meanwhile.
    /// Starting waits for the database and the status watches' first scans.
    ///
    /// # Errors
    ///
    /// Returns an error when the database, the legacy import, the status watches or the saved
    /// viewer tabs fail.
    pub async fn start(
        database_path: &Path,
        catalogue: SharedProjectCatalogue,
        data_root: &Path,
        settings: GitSettings,
        box_sync: GitBoxSync,
        diff_window: Option<DiffWindowCommand>,
    ) -> anyhow::Result<Self> {
        Self::start_with_settings(
            database_path,
            catalogue,
            data_root,
            settings.store(),
            box_sync,
            diff_window,
        )
        .await
    }

    pub(crate) async fn start_with_settings(
        database_path: &Path,
        catalogue: SharedProjectCatalogue,
        data_root: &Path,
        user_settings: TomlSettingsStore,
        box_sync: GitBoxSync,
        diff_window: Option<DiffWindowCommand>,
    ) -> anyhow::Result<Self> {
        let database = SqliteAppState::open(database_path, catalogue).await?;
        let legacy_import = import_legacy_database(&database, data_root)
            .await
            .context("importing gtl-server's legacy database")?;
        import_config_projects(&database, &user_settings).await;
        let mut state = tokio::task::spawn_blocking({
            let data_root = data_root.to_path_buf();
            move || AppState::open(database, &data_root, user_settings, box_sync)
        })
        .await
        .context("starting the git module's state")??;
        state.diff_window = diff_window;
        let tab_saving = viewer_runtime::restore_viewer_tabs(&state)
            .await
            .context("restoring saved viewer tabs")?;
        let branch_tasks = ProjectBranchesTasks::start(&state);
        Ok(Self {
            state,
            tab_saving,
            branch_tasks,
            legacy_import,
        })
    }

    /// Opens branch state watches beside the module's own service.
    #[must_use]
    pub fn project_branch_watches(&self) -> crate::ProjectBranchWatches {
        crate::ProjectBranchWatches::new(&self.state)
    }

    /// Answers which of core's projects the module manages.
    #[must_use]
    pub fn project_membership(&self) -> crate::GitProjectMembership {
        crate::GitProjectMembership::new(self.state.database.clone())
    }

    /// What this start found of gtl-server's legacy database.
    #[must_use]
    pub const fn legacy_import(&self) -> LegacyImport {
        self.legacy_import
    }

    /// The module's gRPC services with their message limits, for a listener that adds its own
    /// authentication, admission, health and reflection.
    #[must_use]
    pub fn routes(&self) -> tonic::service::Routes {
        server::application_routes(&self.state)
    }

    /// Serves the module's services with health and reflection on gtl's local socket until
    /// `shutdown` completes, then drains them within a bounded grace period.
    ///
    /// # Errors
    ///
    /// Returns an error when the gRPC server fails or stops on its own.
    pub fn serve_local(
        &self,
        listener: LocalListener,
        shutdown: impl Future<Output = ()> + Send + 'static,
    ) -> impl Future<Output = anyhow::Result<()>> + Send + 'static {
        server::serve(
            listener,
            shutdown,
            SHUTDOWN_GRACE_PERIOD,
            self.state.clone(),
        )
    }

    /// Stops following branch state and saving the viewer's tabs, after the listeners stopped.
    pub async fn stop(self) {
        self.branch_tasks.stop();
        self.tab_saving.stop().await;
    }
}

/// Moves config.toml's `[[projects]]` entries into the git projects' settings on the first start
/// that can.
async fn import_config_projects(database: &SqliteAppState, user_settings: &TomlSettingsStore) {
    let entries = match user_settings.load_config_project_settings() {
        Ok(entries) => entries,
        Err(error) => {
            tracing::warn!(
                error = format!("{error:#}"),
                "gtl's config.toml [[projects]] entries could not be read for the git module's \
                 project settings; gtl ignores them"
            );
            return;
        }
    };
    let imported = async {
        let mut connection = database.connection().await?;
        import_config_project_settings::execute(
            &entries,
            database.project_catalogue().as_ref(),
            &mut connection,
        )
        .await
        .map_err(anyhow::Error::from)
    }
    .await;
    match imported {
        Ok(ImportConfigProjectSettingsOk::Imported { matched, unmatched })
            if !entries.is_empty() =>
        {
            tracing::info!(
                matched,
                unmatched = ?unmatched,
                "moved gtl's config.toml [[projects]] entries into the git module's project settings"
            );
        }
        Ok(_) => {}
        Err(error) => {
            tracing::warn!(
                error = format!("{error:#}"),
                "gtl's config.toml [[projects]] entries could not move into the git module's \
                 project settings; the next start tries again"
            );
        }
    }
}
