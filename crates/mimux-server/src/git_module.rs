//! Hosts the git module: gtl's server role, served on gtl's local socket for gtl's own clients and
//! on this server's listener beside the application's services.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
    time::Duration,
};

use anyhow::Context as _;
use gtl_server::{
    DiffWindowCommand, GitBoxSync, GitModule, GitProjectMembership, GitSettings, LegacyImport,
    LocalEndpoint, LocalListener, ProjectBranchWatches,
};
use mimux_application::ports::GitProjects;
use mimux_models::ProjectId;
use tokio_util::sync::CancellationToken;

mod catalogue;

pub(crate) use catalogue::CoreProjectCatalogue;

/// gtl's clients find the module's socket under this variable's directory, as they found
/// gtl-server's.
const DATA_DIRECTORY_VARIABLE: &str = "GIT_TOOLS_DATA_DIR";
const LISTENER_PROBE_TIMEOUT: Duration = Duration::from_secs(1);
/// A server this one replaces can still hold gtl's socket for a moment after it was told to stop.
const LISTENER_BIND_ATTEMPTS: u32 = 10;
const LISTENER_BIND_RETRY: Duration = Duration::from_millis(500);

/// The git module's data root: gtl's own, which holds its socket, artifacts, diffs, and the
/// legacy database it imports.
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

/// The started git module and its local listener's task.
pub(crate) struct GitModuleHost {
    module: GitModule,
    local_listener: tokio::task::JoinHandle<anyhow::Result<()>>,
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
    /// Binds gtl's local socket, then starts the module on the application database, reading
    /// core's projects through `catalogue`, and serves the socket until `shutdown` is cancelled.
    ///
    /// Owning the socket first keeps a legacy gtl-server from writing the database the module
    /// imports. When the socket stays taken or the module cannot start, the error explains why
    /// and the application serves without the git module.
    pub(crate) async fn start(
        database_path: &Path,
        catalogue: gtl_server::SharedProjectCatalogue,
        data_root: &GitDataRoot,
        settings: GitSettings,
        box_sync: GitBoxSync,
        diff_window: Option<DiffWindowCommand>,
        shutdown: &CancellationToken,
    ) -> anyhow::Result<Self> {
        let endpoint = LocalEndpoint::from_root(data_root.as_path())
            .with_context(|| format!("locating gtl's socket under {}", data_root.0.display()))?;
        let listener = bind_listener(&endpoint).await?;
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
        let local_listener =
            tokio::spawn(module.serve_local(listener, shutdown.clone().cancelled_owned()));
        tracing::info!(
            socket = %endpoint.path().display(),
            "git module serving gtl's local socket"
        );
        Ok(Self {
            module,
            local_listener,
        })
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

    /// Waits for the local listener, which ends once shutdown was cancelled, then stops the
    /// module.
    pub(crate) async fn stop(self) -> anyhow::Result<()> {
        let served = self
            .local_listener
            .await
            .context("joining the git module's local listener");
        self.module.stop().await;
        served?
    }
}

async fn bind_listener(endpoint: &LocalEndpoint) -> anyhow::Result<LocalListener> {
    let mut attempt = 1;
    loop {
        match LocalListener::bind(endpoint, LISTENER_PROBE_TIMEOUT).await {
            Ok(listener) => return Ok(listener),
            Err(error) if attempt < LISTENER_BIND_ATTEMPTS => {
                tracing::debug!(%error, attempt, "gtl's socket is not free yet");
                attempt += 1;
                tokio::time::sleep(LISTENER_BIND_RETRY).await;
            }
            Err(error) => {
                return Err(error).with_context(|| {
                    format!(
                        "binding gtl's socket {}; stop gtl-server, which mimux-server replaces",
                        endpoint.path().display()
                    )
                });
            }
        }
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
