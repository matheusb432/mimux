use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use anyhow::{Context as _, anyhow};
use gtl_application::ports::{InMemoryProjectCatalogue, SharedPeerCheckouts};
use gtl_infra::{testing::LocalPeerCheckouts, user_config::TomlSettingsStore};
use mimux_local_transport::{ConfiguredServerPort, LocalEndpoint, LocalListener};
use tokio::{sync::oneshot, task::JoinHandle};
use tonic::transport::Channel;

use crate::{module::GitModule, server::serve};

const SHUTDOWN_GRACE_PERIOD: Duration = Duration::from_millis(250);

/// The git module served on a local endpoint in a data root of a test's own, with its database
/// beside it, as a hermetic mimux-server serves it: the socket of the instance on
/// [`ConfiguredServerPort::DEFAULT`] in the data root's `runtime` directory, which gtl's clients
/// find when `MIMUX_RUNTIME_DIR` names that directory and they select that port.
pub struct ServerHarness {
    #[cfg(feature = "testing")]
    endpoint: LocalEndpoint,
    #[cfg(any(test, feature = "testing"))]
    state: crate::state::AppState,
    shutdown: Option<oneshot::Sender<()>>,
    task: JoinHandle<anyhow::Result<()>>,
    module: Option<GitModule>,
    native_channel: Channel,
    catalogue: Arc<InMemoryProjectCatalogue>,
}

impl ServerHarness {
    pub async fn start(data_root: &Path, settings_path: Option<PathBuf>) -> anyhow::Result<Self> {
        Self::start_with_peers(data_root, settings_path, crate::GitPeers::default()).await
    }

    /// Starts the module comparing branches with the remotes named after `peers` too.
    pub async fn start_with_peers(
        data_root: &Path,
        settings_path: Option<PathBuf>,
        peers: crate::GitPeers,
    ) -> anyhow::Result<Self> {
        Self::start_with_catalogue(data_root, settings_path, peers, Arc::default()).await
    }

    /// Starts the module on `catalogue`'s projects, which a test keeps across restarts.
    pub async fn start_with_catalogue(
        data_root: &Path,
        settings_path: Option<PathBuf>,
        peers: crate::GitPeers,
        catalogue: Arc<InMemoryProjectCatalogue>,
    ) -> anyhow::Result<Self> {
        Self::start_with_peer_checkouts(
            data_root,
            settings_path,
            peers,
            Arc::new(LocalPeerCheckouts::default()),
            catalogue,
        )
        .await
    }

    /// Starts the module reaching the peers' checkouts through `peer_checkouts`; the other
    /// starts find every peer unreachable, so the box sync changes nothing.
    pub async fn start_with_peer_checkouts(
        data_root: &Path,
        settings_path: Option<PathBuf>,
        peers: crate::GitPeers,
        peer_checkouts: SharedPeerCheckouts,
        catalogue: Arc<InMemoryProjectCatalogue>,
    ) -> anyhow::Result<Self> {
        let endpoint = LocalEndpoint::from_runtime_directory(
            data_root.join("runtime"),
            ConfiguredServerPort::DEFAULT,
        )?;
        let listener = LocalListener::bind(&endpoint, Duration::from_secs(1)).await?;
        let database_path = data_root.join("mimux.db");
        if !database_path.exists() {
            gtl_infra::testing::apply_git_catalog(&database_path).await;
        }
        let module = GitModule::start_with_settings(
            &database_path,
            catalogue.clone(),
            data_root,
            TomlSettingsStore::new(settings_path),
            crate::GitBoxSync {
                peers,
                peer_checkouts,
            },
            None,
        )
        .await?;
        let state = module.state.clone();
        let (shutdown, shutdown_receiver) = oneshot::channel();
        let task = tokio::spawn(serve(
            listener,
            wait_for_shutdown(shutdown_receiver),
            SHUTDOWN_GRACE_PERIOD,
            state.clone(),
        ));
        tokio::task::yield_now().await;
        let native_channel = connect_harness_channel(&endpoint).await?;

        Ok(Self {
            #[cfg(feature = "testing")]
            endpoint: endpoint.clone(),
            #[cfg(any(test, feature = "testing"))]
            state,
            shutdown: Some(shutdown),
            task,
            module: Some(module),
            native_channel,
            catalogue,
        })
    }

    #[cfg(feature = "testing")]
    #[must_use]
    pub const fn endpoint(&self) -> &LocalEndpoint {
        &self.endpoint
    }

    #[cfg(feature = "testing")]
    pub fn open_viewer_recipe_batch(
        &self,
        batch: gtl_application::recipes::RecipeBatch,
    ) -> anyhow::Result<()> {
        crate::viewer_runtime::open_recipe_batch(&self.state, batch).map_err(anyhow::Error::from)
    }

    #[cfg(any(test, feature = "testing"))]
    #[must_use]
    pub fn project_status_observations(&self) -> (u64, usize) {
        self.state.project_statuses.observations()
    }

    #[cfg(any(test, feature = "testing"))]
    #[must_use]
    pub fn project_status_monitor_ticks(&self) -> u64 {
        self.state.project_statuses.ticks()
    }

    /// Runs a fetch round, with the box sync around it, now rather than on schedule, and returns
    /// once it ended.
    #[cfg(any(test, feature = "testing"))]
    pub async fn run_fetch_round(&self) {
        self.state.project_branches.run_round().await;
    }

    /// The project catalogue the module reads, which stands in for core's.
    #[must_use]
    pub fn project_catalogue(&self) -> &Arc<InMemoryProjectCatalogue> {
        &self.catalogue
    }

    pub fn begin_shutdown(&mut self) -> anyhow::Result<()> {
        self.shutdown
            .take()
            .context("gRPC server shutdown already started")?
            .send(())
            .map_err(|()| anyhow!("gRPC server stopped before shutdown"))
    }

    pub async fn wait(mut self) -> anyhow::Result<()> {
        let served = (&mut self.task).await;
        if let Some(module) = self.module.take() {
            module.stop().await;
        }
        served??;
        Ok(())
    }

    pub async fn stop(mut self) -> anyhow::Result<()> {
        self.begin_shutdown()?;
        self.wait().await
    }

    #[cfg(test)]
    pub(crate) fn project_status_workers(&self) -> std::sync::Arc<tokio::sync::Semaphore> {
        self.state.viewer_project_status_workers.clone()
    }

    /// A channel to the module on its local endpoint.
    #[must_use]
    pub fn native_channel(&self) -> Channel {
        self.native_channel.clone()
    }
}

async fn wait_for_shutdown(shutdown_receiver: oneshot::Receiver<()>) {
    let _ = shutdown_receiver.await;
}

async fn connect_harness_channel(endpoint: &LocalEndpoint) -> anyhow::Result<Channel> {
    endpoint
        .connect(Duration::from_secs(1), Duration::from_secs(30))
        .await
        .map_err(anyhow::Error::from)
}
