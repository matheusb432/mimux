//! Runs the tasks module alone, as pwf's process suites need it: on pwf's socket, over the
//! database `PWF_DATABASE_PATH` names, with `PWF_TEST_FLEET` naming a TOML file of this box's
//! `box_name` and its `peers`, which the server rereads while it runs, and with the project
//! catalogue kept in that database in place of core's. mimux-server hosts the module in
//! production.

use std::{path::PathBuf, sync::Arc, time::Duration};

use anyhow::Context as _;
use pwf_infra::{project_catalogue_fake::FakeProjectCatalogue, user_settings::TomlSettingsStore};
use pwf_models::{change::BoxName, fleet::Fleet, project::HomeDirectory};
use pwf_server::{AppState, LocalEndpoint, LocalListener, ServerLifecycle, serve_alone};
use serde::Deserialize;
use tokio::sync::watch;

const FLEET_REREAD_INTERVAL: Duration = Duration::from_millis(100);
const SHUTDOWN_GRACE_PERIOD: Duration = Duration::from_secs(10);

#[derive(Deserialize)]
struct FleetFile {
    box_name: String,
    peers: Vec<String>,
}

fn read_fleet(path: Option<&PathBuf>) -> anyhow::Result<Fleet> {
    let Some(file) = path.filter(|path| path.exists()) else {
        return Ok(Fleet::standalone(BoxName::try_new("test")?));
    };
    let fleet: FleetFile = toml::from_str(&std::fs::read_to_string(file)?)?;
    Ok(Fleet::try_new(
        BoxName::try_new(fleet.box_name)?,
        fleet
            .peers
            .into_iter()
            .map(BoxName::try_new)
            .collect::<Result<_, _>>()?,
    )?)
}

/// Rereads the fleet file while the server runs, so a test can name peers after it started.
async fn follow_fleet(fleet_file: Option<PathBuf>, fleet: watch::Sender<Fleet>) {
    loop {
        tokio::time::sleep(FLEET_REREAD_INTERVAL).await;
        let Ok(current) = read_fleet(fleet_file.as_ref()) else {
            continue;
        };
        fleet.send_if_modified(|held| replace_if_changed(held, current));
    }
}

fn replace_if_changed(held: &mut Fleet, current: Fleet) -> bool {
    let changed = *held != current;
    *held = current;
    changed
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let database_path = pwf_infra::database::legacy_database_path()?;
    let pool = pwf_infra::database::build_pool(&database_path)
        .await
        .with_context(|| format!("opening the project database {}", database_path.display()))?;
    pwf_infra::database::migrate_database(&pool).await?;
    let home = directories::BaseDirs::new()
        .map(|directories| HomeDirectory::new(directories.home_dir().to_path_buf()))
        .context("resolving the home directory")?;
    let fleet_file = std::env::var_os("PWF_TEST_FLEET").map(PathBuf::from);
    let (fleet_sender, fleet) = watch::channel(read_fleet(fleet_file.as_ref())?);
    tokio::spawn(follow_fleet(fleet_file, fleet_sender));
    let catalogue = Arc::new(FakeProjectCatalogue::new(pool.clone()));
    let state = AppState::new(
        pool,
        home,
        TomlSettingsStore::from_environment(),
        fleet,
        catalogue,
    );
    let endpoint = LocalEndpoint::from_environment()?;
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
