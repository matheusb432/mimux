use std::time::Duration;

use anyhow::{Context as _, ensure};
use mimux_local_transport::{LocalEndpoint, LocalListener};
use pwf_client::PwfClient;
use pwf_infra::user_settings::TomlSettingsStore;
use pwf_models::project::HomeDirectory;
use pwf_server::{AppState, ServerLifecycle, ServerState, serve_alone};
use tokio::sync::{oneshot, watch};
use tonic::transport::Channel;

const SERVER_OBSERVATION_TIMEOUT: Duration = Duration::from_secs(5);

pub(crate) struct TestServer {
    pub(crate) root: tempfile::TempDir,
    endpoint: LocalEndpoint,
    pub(crate) client: PwfClient,
    shutdown: Option<oneshot::Sender<()>>,
    lifecycle: watch::Receiver<ServerState>,
    task: Option<tokio::task::JoinHandle<anyhow::Result<()>>>,
}

impl TestServer {
    pub(crate) async fn start(shutdown_grace_period: Duration) -> anyhow::Result<Self> {
        Self::start_with(shutdown_grace_period, |state| state).await
    }

    pub(crate) async fn start_with(
        shutdown_grace_period: Duration,
        configure: impl FnOnce(AppState) -> AppState,
    ) -> anyhow::Result<Self> {
        let root = tempfile::tempdir()?;
        let database_path = root.path().join("pwf.sqlite3");
        {
            let pool = pwf_infra::database::build_pool(&database_path).await?;
            pwf_infra::database::migrate_database(&pool).await?;
            pool.close().await;
        }
        let pool = pwf_infra::database::build_pool(&database_path).await?;
        let home_path = root.path().join("home");
        std::fs::create_dir_all(&home_path)?;
        let catalogue = std::sync::Arc::new(
            pwf_infra::project_catalogue_fake::FakeProjectCatalogue::new(pool.clone()),
        );
        let state = configure(AppState::new(
            pool,
            HomeDirectory::new(home_path),
            TomlSettingsStore::new(Some(root.path().join("config.toml"))),
            tokio::sync::watch::channel(pwf_models::fleet::Fleet::standalone(
                pwf_models::change::BoxName::try_new("test")?,
            ))
            .1,
            catalogue,
        ));

        let endpoint = LocalEndpoint::from_root(root.path().join("runtime"))?;
        let listener = LocalListener::bind(&endpoint, Duration::from_millis(250)).await?;
        let (shutdown_sender, shutdown_receiver) = oneshot::channel();
        let (lifecycle_handle, mut lifecycle) = ServerLifecycle::channel();
        let task = tokio::spawn(serve_alone(
            listener,
            async move {
                let _ = shutdown_receiver.await;
            },
            shutdown_grace_period,
            state,
            lifecycle_handle,
        ));
        wait_for_state(&mut lifecycle, ServerState::Serving).await?;
        let client = PwfClient::connect(&endpoint).await?;

        Ok(Self {
            root,
            endpoint,
            client,
            shutdown: Some(shutdown_sender),
            lifecycle,
            task: Some(task),
        })
    }

    /// Connects another client that attributes its requests to `box_name`.
    pub(crate) async fn client_from_box(&self, box_name: &str) -> anyhow::Result<PwfClient> {
        Ok(PwfClient::connect(&self.endpoint)
            .await?
            .with_box_name(pwf_client::change::BoxName::try_new(box_name)?))
    }

    /// Opens the server's database for assertions about durable state.
    pub(crate) async fn database(&self) -> anyhow::Result<sqlx::SqlitePool> {
        pwf_infra::database::build_pool(&self.root.path().join("pwf.sqlite3")).await
    }

    pub(crate) async fn channel(&self) -> anyhow::Result<Channel> {
        Ok(self
            .endpoint
            .connect(SERVER_OBSERVATION_TIMEOUT, SERVER_OBSERVATION_TIMEOUT)
            .await?)
    }

    pub(crate) fn begin_shutdown(&mut self) -> anyhow::Result<()> {
        let shutdown = self
            .shutdown
            .take()
            .context("server shutdown sender is missing")?;
        shutdown
            .send(())
            .map_err(|()| anyhow::anyhow!("server shutdown receiver is closed"))
    }

    pub(crate) async fn wait_for(&mut self, state: ServerState) -> anyhow::Result<()> {
        wait_for_state(&mut self.lifecycle, state).await
    }

    pub(crate) async fn finish(mut self) -> anyhow::Result<()> {
        if self.shutdown.is_some() {
            self.begin_shutdown()?;
        }
        let task = self.task.take().context("server task is missing")?;
        let outcome = tokio::time::timeout(SERVER_OBSERVATION_TIMEOUT, task).await?;
        outcome??;
        ensure!(
            *self.lifecycle.borrow() == ServerState::Stopped,
            "server lifecycle did not reach stopped"
        );
        Ok(())
    }
}

async fn wait_for_state(
    lifecycle: &mut watch::Receiver<ServerState>,
    expected: ServerState,
) -> anyhow::Result<()> {
    tokio::time::timeout(
        SERVER_OBSERVATION_TIMEOUT,
        observe_state(lifecycle, expected),
    )
    .await??;
    Ok(())
}

async fn observe_state(
    lifecycle: &mut watch::Receiver<ServerState>,
    expected: ServerState,
) -> anyhow::Result<()> {
    loop {
        if *lifecycle.borrow_and_update() == expected {
            return Ok(());
        }
        lifecycle.changed().await?;
    }
}

#[derive(Clone, Copy)]
pub(crate) struct ReleaseRequest;

impl tonic::service::Interceptor for ReleaseRequest {
    fn call(
        &mut self,
        mut request: tonic::Request<()>,
    ) -> Result<tonic::Request<()>, tonic::Status> {
        request.metadata_mut().insert(
            "pwf-client-version",
            tonic::metadata::MetadataValue::from_static(env!("CARGO_PKG_VERSION")),
        );
        Ok(request)
    }
}
