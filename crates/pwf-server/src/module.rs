//! The tasks module that mimux-server hosts: pwf's services, its task-file and snapshot workers,
//! its record kinds, and this box's live claims, which travel to the peers as the module's
//! presence list.

use std::{
    collections::BTreeMap,
    future::Future,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use anyhow::Context as _;
use prost::Message as _;
use pwf_application::{ports::project_catalogue::ProjectCatalogue, settings::get_user_settings};
use pwf_infra::{
    database::legacy_import::{LegacyImport, import_legacy_database},
    record_kinds::TasksRecordKinds,
    user_settings::TomlSettingsStore,
};
use pwf_local_transport::LocalListener;
use pwf_models::{change::BoxName, fleet::Fleet, project::HomeDirectory};
use pwf_wire::{pb, pb::task_service_server::TaskService, proto::task::decode_task_claim};
use sqlx::SqlitePool;
use tokio::sync::{Notify, watch};

use crate::{
    AppState,
    server::{self, BackgroundWorkers, LongLivedStreams},
    services::TaskGrpcService,
};

const SHUTDOWN_GRACE_PERIOD: Duration = Duration::from_secs(10);

/// Where the tasks module reads pwf's user settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TasksSettings {
    /// pwf's usual file: `PWF_CONFIG`, else `pwf/config.toml` in the user's configuration
    /// directory.
    User,
    /// A file of the caller's own, as a hermetic server keeps beside its data.
    File(PathBuf),
}

impl TasksSettings {
    fn store(self) -> TomlSettingsStore {
        match self {
            Self::User => TomlSettingsStore::from_environment(),
            Self::File(path) => TomlSettingsStore::new(Some(path)),
        }
    }
}

/// What the tasks module starts on.
pub struct TasksModuleStart {
    /// The application database, whose tasks catalog is applied.
    pub pool: SqlitePool,
    /// Resolves the `~/` paths of projects that replicate between boxes.
    pub home: HomeDirectory,
    pub settings: TasksSettings,
    /// This box and the peers the replica layer replicates with, as they change.
    pub fleet: watch::Receiver<Fleet>,
    /// pwf-server's database, which the first start beside it imports.
    pub legacy_database: Option<PathBuf>,
    /// The box's project list, which mimux's core owns.
    pub catalogue: Arc<dyn ProjectCatalogue>,
}

/// The started tasks module.
pub struct TasksModule {
    state: AppState,
    workers: BackgroundWorkers,
    streams: LongLivedStreams,
    legacy_import: LegacyImport,
}

impl TasksModule {
    /// Imports pwf-server's database when one sits at `legacy_database`, then starts the
    /// module's workers.
    ///
    /// The caller owns pwf's local endpoint, so no pwf-server writes the legacy database
    /// meanwhile.
    ///
    /// # Errors
    ///
    /// Returns an error when the legacy import fails.
    pub async fn start(start: TasksModuleStart) -> anyhow::Result<Self> {
        let legacy_import = match &start.legacy_database {
            Some(path) => import_legacy_database(&start.pool, path)
                .await
                .context("importing pwf-server's legacy database")?,
            None => LegacyImport::Absent,
        };
        let state = AppState::new(
            start.pool,
            start.home,
            start.settings.store(),
            start.fleet,
            start.catalogue,
        );
        Ok(Self::from_state(state, legacy_import))
    }

    /// Starts the module's workers on a composed state, as the module's tests do.
    #[must_use]
    pub fn from_state(state: AppState, legacy_import: LegacyImport) -> Self {
        let streams = LongLivedStreams::from_state(&state);
        let workers = BackgroundWorkers::spawn(state.clone());
        Self {
            state,
            workers,
            streams,
            legacy_import,
        }
    }

    /// What this start found of pwf-server's legacy database.
    #[must_use]
    pub const fn legacy_import(&self) -> LegacyImport {
        self.legacy_import
    }

    /// The module's gRPC services with their message limits and pwf's release check, for a
    /// listener that adds its own authentication, admission, health and reflection.
    #[must_use]
    pub fn routes(&self) -> tonic::service::Routes {
        server::application_routes(&self.state)
    }

    /// Serves the module's services with health and reflection on pwf's local socket until
    /// `shutdown` completes, then drains them within a bounded grace period.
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

    /// The module's record kinds, which apply through the database the replica layer writes.
    ///
    /// # Errors
    ///
    /// Fails only when a kind's name is invalid.
    pub fn record_kinds(&self) -> anyhow::Result<TasksRecordKinds> {
        TasksRecordKinds::new(self.state.home.clone())
    }

    /// Follows records the replica layer applied: the module rereads its projects and watches
    /// the task directories they name.
    pub async fn records_applied(&self) {
        self.state.projects.forget_cached_projects().await;
        self.state.task_directories_changed.notify_one();
    }

    /// Wakes after each write of the module's replicated tables.
    #[must_use]
    pub fn registry_changed(&self) -> Arc<Notify> {
        Arc::clone(&self.state.registry_changed)
    }

    /// Advances after each grant or release of this box's own claims.
    #[must_use]
    pub fn local_claims_changed(&self) -> watch::Receiver<u64> {
        self.state.local_claims_revision.subscribe()
    }

    /// This box's own live claims, each encoded as a presence entry.
    #[must_use]
    pub fn local_claims_presence(&self) -> Vec<Vec<u8>> {
        self.state
            .task_claims
            .list_local()
            .into_iter()
            .map(|claim| pb::TaskClaim::from(claim).encode_to_vec())
            .collect()
    }

    /// Shows `peer`'s live claims, as its presence list holds them, in place of those it held
    /// before.
    ///
    /// # Errors
    ///
    /// Fails when the peer's name or an entry is not a claim; the peer's claims stay as they
    /// were.
    pub fn receive_peer_claims(&self, peer: &str, entries: &[&[u8]]) -> anyhow::Result<()> {
        let peer = BoxName::try_new(peer).context("naming the peer whose claims arrived")?;
        let mut claims = BTreeMap::new();
        for entry in entries {
            let claim = pb::TaskClaim::decode(*entry).context("reading a peer's claim")?;
            let claim = decode_task_claim(claim).context("reading a peer's claim")?;
            claims.insert(claim.task_id.clone(), claim);
        }
        self.state.task_claims.replace_peer(&peer, claims);
        Ok(())
    }

    /// Stops showing `peer`'s claims, as its stream ended.
    pub fn forget_peer_claims(&self, peer: &str) {
        if let Ok(peer) = BoxName::try_new(peer) {
            self.state.task_claims.remove_peer(&peer);
        }
    }

    /// Reads a task in process, as `GetTask` answers on the socket.
    ///
    /// # Errors
    ///
    /// Returns the status the handler answers, such as `NOT_FOUND` for a task no file holds.
    pub async fn get_task(&self, id: String) -> Result<pb::GetTaskResponse, tonic::Status> {
        TaskService::get_task(
            &TaskGrpcService::new(self.state.clone()),
            tonic::Request::new(pb::GetTaskRequest { id }),
        )
        .await
        .map(tonic::Response::into_inner)
    }

    /// Lists tasks in process, as `ListTasks` answers on the socket.
    ///
    /// # Errors
    ///
    /// Returns the status the handler answers.
    pub async fn list_tasks(
        &self,
        request: pb::ListTasksRequest,
    ) -> Result<pb::ListTasksResponse, tonic::Status> {
        TaskService::list_tasks(
            &TaskGrpcService::new(self.state.clone()),
            tonic::Request::new(request),
        )
        .await
        .map(tonic::Response::into_inner)
    }

    /// Follows task changes in process, as `WatchTaskChanges` answers on the socket: the changes
    /// after `after_seq`, or from the current head without it, then each change as it commits,
    /// with heartbeats between.
    ///
    /// # Errors
    ///
    /// Returns the status the handler answers.
    pub async fn watch_task_changes(
        &self,
        after_seq: Option<u64>,
    ) -> Result<
        std::pin::Pin<
            Box<
                dyn futures::Stream<Item = Result<pb::WatchTaskChangesResponse, tonic::Status>>
                    + Send,
            >,
        >,
        tonic::Status,
    > {
        TaskService::watch_task_changes(
            &TaskGrpcService::new(self.state.clone()),
            tonic::Request::new(pb::WatchTaskChangesRequest { after_seq }),
        )
        .await
        .map(tonic::Response::into_inner)
    }

    /// Adds a task in process, as `CreateTask` answers on the socket, attributed to this box.
    ///
    /// # Errors
    ///
    /// Returns the status the handler answers.
    pub async fn create_task(
        &self,
        request: pb::CreateTaskRequest,
    ) -> Result<pb::CreateTaskResponse, tonic::Status> {
        let mut request = tonic::Request::new(request);
        let box_name = self.state.fleet.borrow().box_name().to_string();
        if let Ok(value) = box_name.parse() {
            request
                .metadata_mut()
                .insert(pwf_wire::change::BOX_NAME_METADATA_KEY, value);
        }
        TaskService::create_task(&TaskGrpcService::new(self.state.clone()), request)
            .await
            .map(tonic::Response::into_inner)
    }

    /// Renders shorthand into the task it would add, in process, as `RenderTaskShorthand`
    /// answers on the socket.
    ///
    /// # Errors
    ///
    /// Returns the status the handler answers.
    pub async fn render_task_shorthand(
        &self,
        request: pb::RenderTaskShorthandRequest,
    ) -> Result<pb::RenderTaskShorthandResponse, tonic::Status> {
        TaskService::render_task_shorthand(
            &TaskGrpcService::new(self.state.clone()),
            tonic::Request::new(request),
        )
        .await
        .map(tonic::Response::into_inner)
    }

    /// The session settings `pwf session` reads.
    ///
    /// # Errors
    ///
    /// Fails when the user settings are invalid or unreadable.
    pub async fn session_settings(&self) -> anyhow::Result<pwf_models::settings::SessionSettings> {
        let store = self.state.user_settings.clone();
        let settings = tokio::task::spawn_blocking(move || {
            get_user_settings::execute(get_user_settings::GetUserSettings, &store)
        })
        .await
        .context("reading pwf's user settings")??;
        Ok(settings.session().clone())
    }

    /// Ends the module's long-lived streams, such as task-change watches and confirmations, so
    /// the listeners can drain.
    pub fn close_streams(&self) {
        self.streams.close();
    }

    /// Stops the module's workers, after the listeners stopped.
    pub async fn stop(self) {
        self.streams.close();
        self.workers.stop().await;
    }
}

#[cfg(test)]
mod tests;

/// pwf-server's database, which the tasks module imports: `PWF_DATABASE_PATH`, else
/// `pwf/pwf.sqlite3` in the platform data directory.
///
/// # Errors
///
/// Fails when the platform data directory is unknown.
pub fn legacy_database_path() -> anyhow::Result<PathBuf> {
    pwf_infra::database::legacy_database_path()
}

/// Whether `path` names a database the import would read.
#[must_use]
pub fn legacy_database_exists(path: &Path) -> bool {
    path.exists()
}
