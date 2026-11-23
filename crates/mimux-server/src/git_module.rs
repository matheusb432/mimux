//! Hosts the git module: gtl's server role, served beside the application's services on this
//! server's listeners.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
};

use anyhow::Context as _;
use gtl_server::{
    DiffWindowCommand, GitBoxSync, GitModule, GitProjectMembership, GitSettings, LegacyImport,
    ProjectBranchWatches,
};
use mimux_application::ports::GitProjects;
use mimux_models::ProjectId;

mod catalogue;

pub(crate) use catalogue::CoreProjectCatalogue;

/// gtl's data root, which its clients name with this variable too.
const DATA_DIRECTORY_VARIABLE: &str = "GIT_TOOLS_DATA_DIR";

/// The git module's data root: gtl's own, which holds its artifacts, diffs, and the legacy
/// database it imports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GitDataRoot(PathBuf);

impl GitDataRoot {
    /// Resolves gtl's data root beside the application's: `git-tools` in the application data
    /// root, unless gtl's clients name another with `GIT_TOOLS_DATA_DIR`, which a hermetic server
    /// ignores.
    pub(crate) fn resolve(
        hermetic: bool,
        application_data_root: &Path,
        data_directory_variable: Option<PathBuf>,
    ) -> Self {
        let named =
            data_directory_variable.filter(|directory| !hermetic && directory.is_absolute());
        Self(named.unwrap_or_else(|| application_data_root.join("git-tools")))
    }

    pub(crate) fn from_environment(hermetic: bool, application_data_root: &Path) -> Self {
        Self::resolve(
            hermetic,
            application_data_root,
            std::env::var_os(DATA_DIRECTORY_VARIABLE).map(PathBuf::from),
        )
    }

    pub(crate) fn as_path(&self) -> &Path {
        &self.0
    }
}

/// What the rest of the server reaches of the git module once it started: the branch watches the
/// browser's streams follow, and which projects it manages.
#[derive(Clone, Default)]
pub(crate) struct GitSlot(Arc<OnceLock<GitHandles>>);

struct GitHandles {
    branch_watches: ProjectBranchWatches,
    project_membership: GitProjectMembership,
}

impl GitSlot {
    pub(crate) fn branch_watches(&self) -> Option<&ProjectBranchWatches> {
        self.0.get().map(|handles| &handles.branch_watches)
    }
}

impl GitProjects for GitSlot {
    async fn manages(&self, project: &ProjectId) -> anyhow::Result<bool> {
        let Some(handles) = self.0.get() else {
            return Ok(false);
        };
        let project = gtl_models::projects::catalogue::ProjectId::try_from(project.to_string())
            .with_context(|| format!("naming project {project} to the git module"))?;
        handles.project_membership.contains(&project).await
    }
}

/// The started git module.
pub(crate) struct GitModuleHost {
    module: GitModule,
}

/// Runs the window `gtl diff` opens in its own systemd user scope, so it outlives a server
/// restart, as apps do.
const DIFF_WINDOW_SCOPE: [&str; 8] = [
    "systemd-run",
    "--user",
    "--scope",
    "--quiet",
    "--collect",
    "--description",
    "Mimux Git",
    "--",
];

/// The git window of the mimux-gui installed beside this server, for the server on `port`. A
/// hermetic server opens no window, so its diffs render as artifacts.
pub(crate) fn diff_window(hermetic: bool, port: u16) -> Option<DiffWindowCommand> {
    if hermetic {
        return None;
    }
    let program = std::env::current_exe().ok()?.with_file_name("mimux-gui");
    let command = DiffWindowCommand::new(
        program,
        vec!["--port".into(), port.to_string(), "git".into()],
        vec!["--background".into()],
    );
    Some(if cfg!(target_os = "linux") {
        command.wrapped_in(DIFF_WINDOW_SCOPE.map(String::from).to_vec())
    } else {
        command
    })
}

impl GitModuleHost {
    /// Starts the module on the application database, reading core's projects through
    /// `catalogue`.
    ///
    /// When the module cannot start, the error explains why and the application serves without
    /// the git module.
    pub(crate) async fn start(
        database_path: &Path,
        catalogue: gtl_server::SharedProjectCatalogue,
        data_root: &GitDataRoot,
        settings: GitSettings,
        box_sync: GitBoxSync,
        diff_window: Option<DiffWindowCommand>,
    ) -> anyhow::Result<Self> {
        let module = GitModule::start(
            database_path,
            catalogue,
            &data_root.0,
            settings,
            box_sync,
            diff_window,
        )
        .await
        .context("starting the git module")?;
        match module.legacy_import() {
            LegacyImport::Imported { rows } => tracing::info!(
                rows,
                data_root = %data_root.0.display(),
                "imported gtl-server's database into the git module"
            ),
            LegacyImport::Renamed => tracing::info!(
                data_root = %data_root.0.display(),
                "renamed gtl-server's already imported database"
            ),
            LegacyImport::Absent => {}
        }
        Ok(Self { module })
    }

    pub(crate) fn routes(&self) -> tonic::service::Routes {
        self.module.routes()
    }

    /// Makes the module's branch watches reachable through `state`.
    pub(crate) fn attach(&self, state: &crate::state::AppState) {
        let _ = state.git.0.set(GitHandles {
            branch_watches: self.module.project_branch_watches(),
            project_membership: self.module.project_membership(),
        });
    }

    /// Stops the module, once the listeners stopped.
    pub(crate) async fn stop(self) {
        self.module.stop().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_data_root_sits_beside_the_application_data_unless_gtl_names_another() {
        let application = Path::new("/home/u/.local/share");

        assert_eq!(
            GitDataRoot::resolve(false, application, None).as_path(),
            Path::new("/home/u/.local/share/git-tools")
        );
        assert_eq!(
            GitDataRoot::resolve(false, application, Some("/srv/gtl".into())).as_path(),
            Path::new("/srv/gtl")
        );
    }

    #[test]
    fn a_hermetic_server_and_a_relative_variable_keep_the_application_data_root() {
        let application = Path::new("/repo/.run/dev-state/data");

        for (hermetic, variable) in [(true, "/srv/gtl"), (false, "relative")] {
            assert_eq!(
                GitDataRoot::resolve(hermetic, application, Some(variable.into())).as_path(),
                Path::new("/repo/.run/dev-state/data/git-tools")
            );
        }
    }
}
