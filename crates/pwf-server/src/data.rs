mod import;

use std::{fs, path::Path, time::Duration};

use anyhow::{Context as _, ensure};
use pwf_infra::database::snapshot;
use pwf_local_transport::{LocalEndpoint, LocalListener};

const SNAPSHOT_FORMAT_VERSION: u32 = 1;
const SNAPSHOT_APPLICATION: &str = "pwf";
const SNAPSHOT_MANIFEST_FILE_NAME: &str = "manifest.json";
const SNAPSHOT_DATABASE_FILE_NAME: &str = "pwf.sqlite3";
const SNAPSHOT_SETTINGS_FILE_NAMES: [&str; 4] =
    ["config.toml", "titles.toml", "session.toml", "running.toml"];

pub struct StagedSnapshot {
    pub snapshot_schema_version: i64,
    pub schema_version: i64,
}

pub async fn export(snapshot_directory: &Path) -> anyhow::Result<i64> {
    let database_path = pwf_infra::database::database_path()?;
    let _lock = import::lock_for_export(&database_path)?;
    fs::create_dir(snapshot_directory).with_context(|| {
        format!(
            "creating snapshot directory {}",
            snapshot_directory.display()
        )
    })?;
    let exported = write_snapshot(snapshot_directory, &database_path).await;
    if exported.is_err() {
        let _ = fs::remove_dir_all(snapshot_directory);
    }
    exported
}

pub async fn stage_import(snapshot_directory: &Path) -> anyhow::Result<StagedSnapshot> {
    let database_path = pwf_infra::database::database_path()?;
    import::stage(snapshot_directory, &database_path).await
}

pub async fn finish_import(snapshot_directory: &Path) -> anyhow::Result<()> {
    let endpoint = LocalEndpoint::from_environment()?;
    let _listener = LocalListener::bind(&endpoint, Duration::from_secs(1))
        .await
        .context("the resident server must be stopped before finishing an import")?;
    let database_path = pwf_infra::database::database_path()?;
    import::finish(
        snapshot_directory,
        &database_path,
        pwf_infra::user_settings::config_path().as_deref(),
    )
}

pub(crate) fn recover_import(database_path: &Path) -> anyhow::Result<()> {
    import::recover(database_path).context("recovering an interrupted data import")
}

async fn write_snapshot(snapshot_directory: &Path, database_path: &Path) -> anyhow::Result<i64> {
    let schema_version = snapshot::export_snapshot(
        database_path,
        &snapshot_directory.join(SNAPSHOT_DATABASE_FILE_NAME),
    )
    .await?;
    if let Some(config_path) = pwf_infra::user_settings::config_path() {
        for filename in SNAPSHOT_SETTINGS_FILE_NAMES {
            let path = config_path.with_file_name(filename);
            if path.is_file() {
                fs::copy(&path, snapshot_directory.join(filename))
                    .with_context(|| format!("copying user settings {}", path.display()))?;
            }
        }
    }
    let manifest = serde_json::json!({
        "format_version": SNAPSHOT_FORMAT_VERSION,
        "application": SNAPSHOT_APPLICATION,
        "schema_version": schema_version,
    });
    fs::write(
        snapshot_directory.join(SNAPSHOT_MANIFEST_FILE_NAME),
        serde_json::to_string_pretty(&manifest)? + "\n",
    )
    .context("writing snapshot manifest")?;
    Ok(schema_version)
}

fn read_manifest(snapshot_directory: &Path) -> anyhow::Result<()> {
    let path = snapshot_directory.join(SNAPSHOT_MANIFEST_FILE_NAME);
    let text = fs::read_to_string(&path)
        .with_context(|| format!("reading snapshot manifest {}", path.display()))?;
    let manifest: serde_json::Value = serde_json::from_str(&text)
        .with_context(|| format!("parsing snapshot manifest {}", path.display()))?;
    let application = manifest["application"].as_str().unwrap_or_default();
    ensure!(
        application == SNAPSHOT_APPLICATION,
        "snapshot belongs to `{application}`, not `{SNAPSHOT_APPLICATION}`"
    );
    ensure!(
        manifest["format_version"].as_u64() == Some(u64::from(SNAPSHOT_FORMAT_VERSION)),
        "snapshot format version {} is unsupported; expected {SNAPSHOT_FORMAT_VERSION}",
        manifest["format_version"]
    );
    ensure!(
        manifest["schema_version"].is_i64(),
        "snapshot manifest {} has no integer schema_version",
        path.display()
    );
    Ok(())
}
