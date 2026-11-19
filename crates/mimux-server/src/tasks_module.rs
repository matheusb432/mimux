//! Hosts the tasks module: pwf's server role, served on pwf's local socket for pwf's own clients
//! and on this server's listener beside the application's services, replicating through the
//! replica layer with this box's live claims as its presence list.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
    time::Duration,
};

use anyhow::Context as _;
use mimux_models::MachineName;
use mimux_replica_application::get_replica_peers;
use mimux_replica_models::{PresenceEntry, PresenceList, ReplicaModuleName};
use pwf_models::{change::BoxName, project::HomeDirectory};
use pwf_server::{
    Fleet, LegacyImport, LocalEndpoint, LocalListener, TasksModule, TasksModuleStart, TasksSettings,
};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

use crate::state::AppState;

mod catalogue;
mod tracker;

pub(crate) use catalogue::CoreProjectCatalogue;
pub(crate) use tracker::ModuleTaskTracker;

/// pwf's clients find the module's socket in this directory, as they found pwf-server's.
const RUNTIME_DIRECTORY_VARIABLE: &str = "PWF_RUNTIME_DIR";
/// The replica layer carries the module's live claims under this name.
const PRESENCE_MODULE: &str = "tasks";
const LISTENER_PROBE_TIMEOUT: Duration = Duration::from_secs(1);
/// A pwf-server this one replaces can still hold pwf's socket for a moment after it was told to
/// stop.
const LISTENER_BIND_ATTEMPTS: u32 = 10;
const LISTENER_BIND_RETRY: Duration = Duration::from_millis(500);
/// How often the fleet follows the joined peers, beside each joined peer's stream.
const FLEET_REFRESH_INTERVAL: Duration = Duration::from_secs(10);

/// This user's home, against which the module resolves its projects' `~/` paths.
pub(crate) fn user_home() -> anyhow::Result<HomeDirectory> {
    directories::BaseDirs::new()
        .map(|directories| HomeDirectory::new(directories.home_dir().to_path_buf()))
        .context("resolving the home directory for the tasks module's projects")
}

/// Where the module keeps pwf's socket, settings and the legacy database it imports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TasksPaths {
    runtime: PathBuf,
    settings: TasksSettings,
    legacy_database: Option<PathBuf>,
}

impl TasksPaths {
    /// pwf's usual places, unless the server is hermetic, which keeps all three under the
    /// application data root.
    pub(crate) fn resolve(
        hermetic: bool,
        application_data_root: &Path,
        runtime_directory_variable: Option<PathBuf>,
        default_runtime: PathBuf,
        legacy_database: Option<PathBuf>,
    ) -> Self {
        if hermetic {
            let root = application_data_root.join("pwf");
            return Self {
                runtime: root.join("runtime"),
                settings: TasksSettings::File(root.join("config.toml")),
                legacy_database: Some(root.join("pwf.sqlite3")),
            };
        }
        Self {
            runtime: runtime_directory_variable
                .filter(|directory| directory.is_absolute())
                .unwrap_or(default_runtime),
            settings: TasksSettings::User,
            legacy_database,
        }
    }

    pub(crate) fn from_environment(hermetic: bool, application_data_root: &Path) -> Self {
        let default_runtime = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .filter(|directory| directory.is_absolute())
            .unwrap_or_else(std::env::temp_dir)
            .join("pwf");
        Self::resolve(
            hermetic,
            application_data_root,
            std::env::var_os(RUNTIME_DIRECTORY_VARIABLE).map(PathBuf::from),
            default_runtime,
            pwf_server::legacy_database_path().ok(),
        )
    }
}

/// The tasks module once it started, which the task tracker and replication reach.
#[derive(Clone, Default)]
pub(crate) struct TasksSlot(Arc<OnceLock<Arc<TasksModule>>>);

impl TasksSlot {
    pub(crate) fn get(&self) -> Option<&Arc<TasksModule>> {
        self.0.get()
    }

    fn set(&self, module: Arc<TasksModule>) {
        let _ = self.0.set(module);
    }
}

/// The started tasks module and its listener's and followers' tasks.
pub(crate) struct TasksModuleHost {
    module: Arc<TasksModule>,
    local_listener: tokio::task::JoinHandle<anyhow::Result<()>>,
    followers: Vec<tokio::task::JoinHandle<()>>,
}

impl TasksModuleHost {
    /// Binds pwf's local socket, then starts the module on the application database, importing
    /// pwf-server's database when one sits where pwf kept it, and serves the socket until
    /// `shutdown` is cancelled.
    ///
    /// Owning the socket first keeps a legacy pwf-server from writing the database the module
    /// imports. When the socket stays taken or the module cannot start, the error explains why
    /// and the application serves without the tasks module.
    pub(crate) async fn start(
        state: &AppState,
        paths: &TasksPaths,
        fleet: watch::Receiver<Fleet>,
        shutdown: &CancellationToken,
    ) -> anyhow::Result<Self> {
        let endpoint = LocalEndpoint::from_root(&paths.runtime)
            .with_context(|| format!("locating pwf's socket under {}", paths.runtime.display()))?;
        let listener = bind_listener(&endpoint).await?;
        let catalogue = CoreProjectCatalogue::new(state.clone());
        let catalogue_follower = catalogue.follow_changes(shutdown.clone());
        let catalogue_for_registration = catalogue.clone();
        let module = TasksModule::start(TasksModuleStart {
            pool: state.database.clone(),
            home: user_home()?,
            settings: paths.settings.clone(),
            fleet,
            legacy_database: paths.legacy_database.clone(),
            catalogue: Arc::new(catalogue.clone()),
        })
        .await
        .context("starting the tasks module")?;
        match module.legacy_import() {
            LegacyImport::Imported { rows, versions } => tracing::info!(
                rows,
                versions,
                "imported pwf-server's database into the tasks module"
            ),
            LegacyImport::Renamed => {
                tracing::info!("renamed pwf-server's already imported database");
            }
            LegacyImport::Absent => {}
        }
        if let Err(error) = catalogue_for_registration
            .register_legacy_projects(user_home()?.as_path())
            .await
        {
            tracing::warn!(error = %format!("{error:#}"), "registering the tasks module's legacy projects in core failed");
        }
        let module = Arc::new(module);
        let local_listener = tokio::spawn(module.serve_local(listener, {
            let shutdown = shutdown.clone();
            let module = Arc::clone(&module);
            async move {
                shutdown.cancelled().await;
                module.close_streams();
            }
        }));
        tracing::info!(
            socket = %endpoint.path().display(),
            "tasks module serving pwf's local socket"
        );
        Ok(Self {
            module,
            local_listener,
            followers: vec![catalogue_follower],
        })
    }

    pub(crate) fn routes(&self) -> tonic::service::Routes {
        self.module.routes()
    }

    /// Makes the module reachable through `state`, and follows the replica layer: publishes
    /// this box's live claims, shows the peers' claims while their streams last, and wakes the
    /// record streams after the module's own writes.
    pub(crate) fn attach(&mut self, state: &AppState, shutdown: &CancellationToken) {
        state.tasks.set(Arc::clone(&self.module));
        self.followers.push(tokio::spawn(publish_local_claims(
            Arc::clone(&self.module),
            state.clone(),
            shutdown.clone(),
        )));
        self.followers.push(tokio::spawn(follow_peer_claims(
            Arc::clone(&self.module),
            state.clone(),
            shutdown.clone(),
        )));
        self.followers.push(tokio::spawn(follow_module_writes(
            Arc::clone(&self.module),
            state.clone(),
            shutdown.clone(),
        )));
    }

    /// Waits for the local listener and the followers, which end once shutdown was cancelled,
    /// then stops the module.
    pub(crate) async fn stop(self) -> anyhow::Result<()> {
        let served = self
            .local_listener
            .await
            .context("joining the tasks module's local listener");
        for follower in self.followers {
            let _ = follower.await;
        }
        match Arc::try_unwrap(self.module) {
            Ok(module) => module.stop().await,
            Err(module) => module.close_streams(),
        }
        served?
    }
}

async fn bind_listener(endpoint: &LocalEndpoint) -> anyhow::Result<LocalListener> {
    let mut attempt = 1;
    loop {
        match LocalListener::bind(endpoint, LISTENER_PROBE_TIMEOUT).await {
            Ok(listener) => return Ok(listener),
            Err(error) if attempt < LISTENER_BIND_ATTEMPTS => {
                tracing::debug!(%error, attempt, "pwf's socket is not free yet");
                attempt += 1;
                tokio::time::sleep(LISTENER_BIND_RETRY).await;
            }
            Err(error) => {
                return Err(error).with_context(|| {
                    format!(
                        "binding pwf's socket {}; stop pwf-server, which mimux-server replaces",
                        endpoint.path().display()
                    )
                });
            }
        }
    }
}

/// This box and the joined peers, as the tasks module names boxes; a peer whose name it cannot
/// take is left out.
///
/// # Errors
///
/// Fails when this box's name is not one the tasks module can take.
pub(crate) fn fleet(
    local: &MachineName,
    peers: impl IntoIterator<Item = MachineName>,
) -> anyhow::Result<Fleet> {
    let box_name = BoxName::try_new(local.to_string())
        .with_context(|| format!("naming this box {local} in the tasks module"))?;
    let peers: Vec<BoxName> = peers
        .into_iter()
        .filter_map(|peer| BoxName::try_new(peer.to_string()).ok())
        .filter(|peer| *peer != box_name)
        .take(Fleet::PEERS_MAX)
        .collect();
    Ok(Fleet::try_new(box_name.clone(), peers).unwrap_or_else(|_| Fleet::standalone(box_name)))
}

/// Follows the joined peers into the module's fleet until shutdown.
pub(crate) async fn follow_fleet(
    db: mimux_infra::app_db::SqliteAppDb,
    local: MachineName,
    fleet: watch::Sender<Fleet>,
    shutdown: CancellationToken,
) {
    loop {
        let joined = get_replica_peers::execute(get_replica_peers::GetReplicaPeers, &db).await;
        let current = joined
            .and_then(|peers| self::fleet(&local, peers.into_iter().map(|peer| peer.machine)));
        match current {
            Ok(current) => {
                fleet.send_if_modified(|held| {
                    let changed = *held != current;
                    *held = current;
                    changed
                });
            }
            Err(error) => tracing::warn!(
                error = format!("{error:#}"),
                "following the joined peers into the tasks module failed"
            ),
        }
        tokio::select! {
            () = shutdown.cancelled() => return,
            () = tokio::time::sleep(FLEET_REFRESH_INTERVAL) => {}
        }
    }
}

fn presence_module() -> anyhow::Result<ReplicaModuleName> {
    ReplicaModuleName::try_new(PRESENCE_MODULE.to_owned())
        .context("naming the tasks module's presence list")
}

async fn publish_local_claims(
    module: Arc<TasksModule>,
    state: AppState,
    shutdown: CancellationToken,
) {
    let Ok(presence) = presence_module() else {
        return;
    };
    // No claim is held before the first change, so the list starts unpublished.
    let mut changed = module.local_claims_changed();
    loop {
        tokio::select! {
            () = shutdown.cancelled() => return,
            result = changed.changed() => {
                if result.is_err() {
                    return;
                }
            }
        }
        let entries = module
            .local_claims_presence()
            .into_iter()
            .filter_map(|entry| PresenceEntry::try_new(entry).ok())
            .collect();
        match PresenceList::try_new(presence.clone(), entries) {
            Ok(list) => state.workspace.presence().publish(list),
            Err(error) => tracing::warn!(%error, "this box's live claims exceed a presence list"),
        }
    }
}

async fn follow_peer_claims(
    module: Arc<TasksModule>,
    state: AppState,
    shutdown: CancellationToken,
) {
    let Ok(tasks) = presence_module() else {
        return;
    };
    let mut peers = state.workspace.presence().peers();
    let mut shown: BTreeMap<MachineName, PresenceList> = BTreeMap::new();
    loop {
        let current: BTreeMap<MachineName, PresenceList> = peers
            .borrow_and_update()
            .iter()
            .filter_map(|(peer, lists)| Some((peer.clone(), lists.get(&tasks)?.clone())))
            .collect();
        for peer in shown.keys().filter(|peer| !current.contains_key(*peer)) {
            module.forget_peer_claims(peer.as_ref());
        }
        for (peer, list) in &current {
            if shown.get(peer) == Some(list) {
                continue;
            }
            let entries: Vec<&[u8]> = list.entries().iter().map(PresenceEntry::as_bytes).collect();
            if let Err(error) = module.receive_peer_claims(peer.as_ref(), &entries) {
                tracing::warn!(
                    %peer,
                    error = format!("{error:#}"),
                    "reading a peer's live claims failed"
                );
            }
        }
        shown = current;
        tokio::select! {
            () = shutdown.cancelled() => return,
            result = peers.changed() => {
                if result.is_err() {
                    return;
                }
            }
        }
    }
}

/// Reads the store's revision after each write of the module's replicated tables, so the record
/// streams serve it to peers at once.
async fn follow_module_writes(
    module: Arc<TasksModule>,
    state: AppState,
    shutdown: CancellationToken,
) {
    let changed = module.registry_changed();
    loop {
        tokio::select! {
            () = shutdown.cancelled() => return,
            () = changed.notified() => state.workspace.refresh(&state.db).await,
        }
    }
}

#[cfg(test)]
mod tests;
