//! Runs the tasks module alone, as pwf's process suites need it: on the socket of the instance
//! `MIMUX_RUNTIME_DIR` and `MIMUX_PORT` select, over the database `PWF_TEST_DATABASE_PATH`
//! names, as a box that replicates with nobody, and with the project catalogue kept in that
//! database in place of core's. mimux-server hosts the module in production.

use std::{path::PathBuf, sync::Arc, time::Duration};

use anyhow::Context as _;
use mimux_local_transport::{LocalEndpoint, LocalListener, instance::port_from_environment};
use pwf_infra::{project_catalogue_fake::FakeProjectCatalogue, user_settings::TomlSettingsStore};
use pwf_models::{change::BoxName, fleet::Fleet, project::HomeDirectory};
use pwf_server::{AppState, ServerLifecycle, serve_alone};
use tokio::sync::watch;

const SHUTDOWN_GRACE_PERIOD: Duration = Duration::from_secs(10);
const DATABASE_PATH_VARIABLE: &str = "PWF_TEST_DATABASE_PATH";

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let database_path = std::env::var_os(DATABASE_PATH_VARIABLE)
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .with_context(|| format!("{DATABASE_PATH_VARIABLE} names no database"))?;
    let pool = pwf_infra::database::build_pool(&database_path)
        .await
        .with_context(|| format!("opening the project database {}", database_path.display()))?;
    pwf_infra::database::migrate_database(&pool).await?;
    let home = directories::BaseDirs::new()
        .map(|directories| HomeDirectory::new(directories.home_dir().to_path_buf()))
        .context("resolving the home directory")?;
    let (_fleet_sender, fleet) = watch::channel(Fleet::standalone(BoxName::try_new("test")?));
    let catalogue = Arc::new(FakeProjectCatalogue::new(pool.clone()));
    let state = AppState::new(
        pool,
        home,
        TomlSettingsStore::from_environment(),
        fleet,
        catalogue,
    );
    let endpoint = LocalEndpoint::for_port(port_from_environment(None)?)?;
    let listener = LocalListener::bind(&endpoint, Duration::from_secs(1)).await?;
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .context("installing the SIGTERM handler")?;
    serve_alone(
        listener,
        async move {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = terminate.recv() => {}
            }
        },
        SHUTDOWN_GRACE_PERIOD,
        state,
        ServerLifecycle::default(),
    )
    .await
}
