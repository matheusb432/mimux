use std::{
    fs, io,
    path::{Path, PathBuf},
};

use anyhow::{Context as _, ensure};
use clap::Subcommand;
use mimux_infra::snapshot;
use serde::{Deserialize, Serialize};

const SNAPSHOT_FORMAT_VERSION: u32 = 1;
const SNAPSHOT_APPLICATION: &str = "mimux";
const SNAPSHOT_MANIFEST_FILE_NAME: &str = "manifest.json";
const SNAPSHOT_DATABASE_FILE_NAME: &str = "mimux.db";
const STAGED_DATABASE_SUFFIX: &str = ".import";

#[derive(Subcommand, Debug)]
pub enum DataCommand {
    Export {
        #[arg(long, value_name = "DIR")]
        to: PathBuf,
    },
    StageImport {
        #[arg(long, value_name = "DIR")]
        from: PathBuf,
    },
    FinishImport,
}

#[derive(Debug, Deserialize, Serialize)]
struct DataSnapshotManifest {
    format_version: u32,
    application: String,
    schema_version: i64,
}

impl DataSnapshotManifest {
    fn new(schema_version: i64) -> Self {
        Self {
            format_version: SNAPSHOT_FORMAT_VERSION,
            application: SNAPSHOT_APPLICATION.to_owned(),
            schema_version,
        }
    }

    fn read(snapshot_directory: &Path) -> anyhow::Result<Self> {
        let path = snapshot_directory.join(SNAPSHOT_MANIFEST_FILE_NAME);
        let text = fs::read_to_string(&path)
            .with_context(|| format!("reading snapshot manifest {}", path.display()))?;
        let manifest: Self = serde_json::from_str(&text)
            .with_context(|| format!("parsing snapshot manifest {}", path.display()))?;
        ensure!(
            manifest.application == SNAPSHOT_APPLICATION,
            "snapshot belongs to `{}`, not `{SNAPSHOT_APPLICATION}`",
            manifest.application
        );
        ensure!(
            manifest.format_version == SNAPSHOT_FORMAT_VERSION,
            "snapshot format version {} is unsupported; expected {SNAPSHOT_FORMAT_VERSION}",
            manifest.format_version
        );
        Ok(manifest)
    }
}

pub(crate) async fn run(command: DataCommand, database: &Path) -> anyhow::Result<()> {
    match command {
        DataCommand::Export { to } => export(database, &to).await,
        DataCommand::StageImport { from } => stage_import(database, &from).await,
        DataCommand::FinishImport => finish_import(database),
    }
}

async fn export(database: &Path, snapshot_directory: &Path) -> anyhow::Result<()> {
    fs::create_dir(snapshot_directory).with_context(|| {
        format!(
            "creating snapshot directory {}",
            snapshot_directory.display()
        )
    })?;
    match write_snapshot(database, snapshot_directory).await {
        Ok(schema_version) => {
            eprintln!(
                "exported Mimux data at schema version {schema_version} to {}",
                snapshot_directory.display()
            );
            Ok(())
        }
        Err(error) => {
            let _ = fs::remove_dir_all(snapshot_directory);
            Err(error)
        }
    }
}

async fn write_snapshot(database: &Path, snapshot_directory: &Path) -> anyhow::Result<i64> {
    let schema_version = snapshot::export_database_snapshot(
        database,
        &snapshot_directory.join(SNAPSHOT_DATABASE_FILE_NAME),
    )
    .await?;
    let manifest = serde_json::to_string_pretty(&DataSnapshotManifest::new(schema_version))
        .context("serializing snapshot manifest")?;
    fs::write(
        snapshot_directory.join(SNAPSHOT_MANIFEST_FILE_NAME),
        manifest + "\n",
    )
    .context("writing snapshot manifest")?;
    Ok(schema_version)
}

async fn stage_import(database: &Path, snapshot_directory: &Path) -> anyhow::Result<()> {
    DataSnapshotManifest::read(snapshot_directory)?;
    let database_directory = database
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .with_context(|| format!("database path has no parent: {}", database.display()))?;
    fs::create_dir_all(database_directory).with_context(|| {
        format!(
            "creating database directory {}",
            database_directory.display()
        )
    })?;

    let staged = staged_database_path(database);
    remove_file_if_present(&staged)?;
    match snapshot::stage_database_snapshot(
        &snapshot_directory.join(SNAPSHOT_DATABASE_FILE_NAME),
        &staged,
        database,
    )
    .await
    {
        Ok(staged_snapshot) => {
            eprintln!(
                "staged Mimux data from {} and migrated schema version {} to {}",
                snapshot_directory.display(),
                staged_snapshot.snapshot_schema_version,
                staged_snapshot.schema_version
            );
            Ok(())
        }
        Err(error) => {
            let _ = fs::remove_file(&staged);
            Err(error)
        }
    }
}

fn finish_import(database: &Path) -> anyhow::Result<()> {
    let staged = staged_database_path(database);
    ensure!(
        staged.is_file(),
        "no staged Mimux import at {}",
        staged.display()
    );
    snapshot::replace_database_file(&staged, database)
}

fn staged_database_path(database: &Path) -> PathBuf {
    let mut path = database.as_os_str().to_os_string();
    path.push(STAGED_DATABASE_SUFFIX);
    path.into()
}

fn remove_file_if_present(path: &Path) -> anyhow::Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => {
            Err(error).with_context(|| format!("removing stale staged import {}", path.display()))
        }
    }
}
