use std::{
    fs, io,
    mem::DropGuard,
    path::{Path, PathBuf},
};

use anyhow::{Context as _, ensure};
use clap::Subcommand;
use mimux_application::workspace::{
    keep_workspace_shared_ids::{self, KeepWorkspaceSharedIds},
    list_shared_workspace_records::{self, ListSharedWorkspaceRecords},
};
use mimux_infra::snapshot;
use mimux_models::workspace::{WorkspaceRecordId, WorkspaceRecordValue};
use mimux_replica_application::ports::ReplicaStore as _;
use mimux_replica_infra::SqliteReplicaStore;
use serde::{Deserialize, Serialize};

const SNAPSHOT_FORMAT_VERSION: u32 = 1;
const SNAPSHOT_APPLICATION: &str = "mimux";
const SNAPSHOT_MANIFEST_FILE_NAME: &str = "manifest.json";
const SNAPSHOT_DATABASE_FILE_NAME: &str = "mimux.db";
/// gtl's `config.toml`, the git module's user settings, which hold no machine-local keys.
const SNAPSHOT_GIT_SETTINGS_FILE_NAME: &str = "git-settings.toml";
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
        /// Imports while this machine shares its workspace with another, replacing it there too.
        #[arg(long)]
        force: bool,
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

/// Runs `command` on `database`, carrying the git module's settings at `git_settings`, when it
/// resolves, with the database.
pub(crate) async fn run(
    command: DataCommand,
    database: &Path,
    git_settings: Option<&Path>,
) -> anyhow::Result<()> {
    match command {
        DataCommand::Export { to } => export(database, git_settings, &to).await,
        DataCommand::StageImport { from, force } => {
            stage_import(database, git_settings, &from, force).await
        }
        DataCommand::FinishImport => finish_import(database, git_settings),
    }
}

async fn export(
    database: &Path,
    git_settings: Option<&Path>,
    snapshot_directory: &Path,
) -> anyhow::Result<()> {
    fs::create_dir(snapshot_directory).with_context(|| {
        format!(
            "creating snapshot directory {}",
            snapshot_directory.display()
        )
    })?;
    let partial_snapshot = DropGuard::new(snapshot_directory, |directory| {
        let _ = fs::remove_dir_all(directory);
    });
    let schema_version = write_snapshot(database, snapshot_directory).await?;
    if let Some(git_settings) = git_settings {
        copy_file_if_present(
            git_settings,
            &snapshot_directory.join(SNAPSHOT_GIT_SETTINGS_FILE_NAME),
        )
        .context("exporting gtl's settings")?;
    }
    DropGuard::dismiss(partial_snapshot);
    eprintln!(
        "exported Mimux data at schema version {schema_version} to {}",
        snapshot_directory.display()
    );
    Ok(())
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

async fn stage_import(
    database: &Path,
    git_settings: Option<&Path>,
    snapshot_directory: &Path,
    force: bool,
) -> anyhow::Result<()> {
    DataSnapshotManifest::read(snapshot_directory)?;
    let replaced = read_replaced_workspace(database, force).await?;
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

    let staged = staged_path(database);
    remove_file_if_present(&staged)?;
    let partial_stage = DropGuard::new(&staged, |path| {
        let _ = fs::remove_file(path);
    });
    let staged_snapshot = stage_snapshot(snapshot_directory, &staged, database, replaced).await?;
    if let Some(git_settings) = git_settings {
        stage_git_settings(snapshot_directory, git_settings)?;
    }
    DropGuard::dismiss(partial_stage);
    eprintln!(
        "staged Mimux data from {} and migrated schema version {} to {}",
        snapshot_directory.display(),
        staged_snapshot.snapshot_schema_version,
        staged_snapshot.schema_version
    );
    Ok(())
}

/// The records the import replaces, which the imported ones that match them keep the shared IDs
/// of; refused while another machine shares this one's workspace, unless forced.
async fn read_replaced_workspace(
    database: &Path,
    force: bool,
) -> anyhow::Result<Vec<(WorkspaceRecordId, WorkspaceRecordValue)>> {
    let Some(replaced) = snapshot::open_replaced_database(database).await? else {
        return Ok(Vec::new());
    };
    let read = async {
        let mut connection = replaced
            .acquire()
            .await
            .context("reading the database the import replaces")?;
        let peers = SqliteReplicaStore.peers(&mut *connection).await?;
        if !force && !peers.is_empty() {
            let names: Vec<&str> = peers.iter().map(|peer| peer.machine.as_ref()).collect();
            anyhow::bail!(
                "this machine shares its workspace with {}, and importing replaces the workspace \
                 there too; pass --force to import anyway",
                names.join(", ")
            );
        }
        list_shared_workspace_records::execute(ListSharedWorkspaceRecords, &mut connection).await
    }
    .await;
    replaced.close().await;
    read
}

async fn stage_snapshot(
    snapshot_directory: &Path,
    staged: &Path,
    database: &Path,
    replaced: Vec<(WorkspaceRecordId, WorkspaceRecordValue)>,
) -> anyhow::Result<snapshot::StagedDatabaseSnapshot> {
    let staged_snapshot = snapshot::stage_database_snapshot(
        &snapshot_directory.join(SNAPSHOT_DATABASE_FILE_NAME),
        staged,
        database,
    )
    .await?;
    let staged_pool = snapshot::open_staged_database(staged).await?;
    let kept = async {
        let mut connection = staged_pool
            .acquire()
            .await
            .context("opening the staged database")?;
        keep_workspace_shared_ids::execute(KeepWorkspaceSharedIds { replaced }, &mut connection)
            .await
    }
    .await;
    staged_pool.close().await;
    kept?;
    Ok(staged_snapshot)
}

/// Stages the snapshot's gtl settings beside this machine's, which a snapshot without them
/// leaves as they are.
fn stage_git_settings(snapshot_directory: &Path, git_settings: &Path) -> anyhow::Result<()> {
    let staged = staged_path(git_settings);
    remove_file_if_present(&staged)?;
    let source = snapshot_directory.join(SNAPSHOT_GIT_SETTINGS_FILE_NAME);
    if !source.is_file() {
        return Ok(());
    }
    if let Some(parent) = git_settings
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent)
            .with_context(|| format!("creating gtl's settings directory {}", parent.display()))?;
    }
    fs::copy(&source, &staged)
        .with_context(|| format!("staging gtl's settings at {}", staged.display()))?;
    Ok(())
}

fn finish_import(database: &Path, git_settings: Option<&Path>) -> anyhow::Result<()> {
    let staged = staged_path(database);
    ensure!(
        staged.is_file(),
        "no staged Mimux import at {}",
        staged.display()
    );
    snapshot::replace_database_file(&staged, database)?;
    let Some(git_settings) = git_settings else {
        return Ok(());
    };
    let staged_settings = staged_path(git_settings);
    if staged_settings.is_file() {
        fs::rename(&staged_settings, git_settings)
            .with_context(|| format!("replacing gtl's settings at {}", git_settings.display()))?;
    }
    Ok(())
}

/// The path an import stages `destination`'s replacement at until it finishes.
fn staged_path(destination: &Path) -> PathBuf {
    let mut path = destination.as_os_str().to_os_string();
    path.push(STAGED_DATABASE_SUFFIX);
    path.into()
}

fn copy_file_if_present(source: &Path, destination: &Path) -> anyhow::Result<()> {
    match fs::copy(source, destination) {
        Ok(_) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error).with_context(|| format!("copying {}", source.display())),
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    async fn database(root: &Path) -> PathBuf {
        let path = mimux_infra::db::database_path_in(root);
        let pool = mimux_infra::db::build_migration_pool(&path).await.unwrap();
        mimux_infra::db::migrate_database(&path, &pool)
            .await
            .unwrap();
        pool.close().await;
        path
    }

    async fn layout_shared_ids(database: &Path) -> Vec<String> {
        let pool = snapshot::open_staged_database(database).await.unwrap();
        let ids = sqlx::query_scalar("SELECT shared_id FROM terminal_layout ORDER BY title")
            .fetch_all(&pool)
            .await
            .unwrap();
        pool.close().await;
        ids
    }

    #[tokio::test]
    async fn importing_into_a_joined_machine_waits_for_force_and_keeps_its_shared_ids() {
        let directory = tempfile::tempdir().unwrap();
        let source = database(&directory.path().join("source")).await;
        let snapshot_directory = directory.path().join("snapshot");
        export(&source, None, &snapshot_directory).await.unwrap();
        let target = database(&directory.path().join("target")).await;
        let pool = mimux_infra::db::build_runtime_pool(&target).await.unwrap();
        sqlx::query(
            "INSERT INTO replica_peer (peer_machine, sync_rev, joined_at) VALUES ('gus', 0, 1)",
        )
        .execute(&pool)
        .await
        .unwrap();
        pool.close().await;

        let refused = stage_import(&target, None, &snapshot_directory, false)
            .await
            .unwrap_err()
            .to_string();
        assert!(
            refused.contains("gus") && refused.contains("--force"),
            "{refused}"
        );
        assert!(!staged_path(&target).exists());

        stage_import(&target, None, &snapshot_directory, true)
            .await
            .unwrap();
        let staged = layout_shared_ids(&staged_path(&target)).await;
        assert_ne!(layout_shared_ids(&source).await, staged);
        assert_eq!(layout_shared_ids(&target).await, staged);
    }

    #[tokio::test]
    async fn gtl_settings_replace_the_receiving_machines_only_when_the_snapshot_carries_them() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let source = database(&root.join("source")).await;
        let source_settings = root.join("source-config/git-tools/config.toml");
        fs::create_dir_all(source_settings.parent().unwrap()).unwrap();
        fs::write(&source_settings, "[tui_push]\nconfirm = false\n").unwrap();
        let target = database(&root.join("target")).await;
        let target_settings = root.join("target-config/git-tools/config.toml");

        let snapshot_directory = root.join("snapshot");
        export(&source, Some(&source_settings), &snapshot_directory)
            .await
            .unwrap();
        stage_import(&target, Some(&target_settings), &snapshot_directory, false)
            .await
            .unwrap();
        assert!(!target_settings.exists(), "staging replaced the settings");
        finish_import(&target, Some(&target_settings)).unwrap();
        assert_eq!(
            fs::read_to_string(&target_settings).unwrap(),
            "[tui_push]\nconfirm = false\n"
        );
        assert!(!staged_path(&target_settings).exists());

        let bare_snapshot = root.join("bare-snapshot");
        export(&source, Some(&root.join("missing.toml")), &bare_snapshot)
            .await
            .unwrap();
        assert!(!bare_snapshot.join(SNAPSHOT_GIT_SETTINGS_FILE_NAME).exists());
        fs::write(staged_path(&target_settings), "stale").unwrap();
        stage_import(&target, Some(&target_settings), &bare_snapshot, false)
            .await
            .unwrap();
        finish_import(&target, Some(&target_settings)).unwrap();
        assert_eq!(
            fs::read_to_string(&target_settings).unwrap(),
            "[tui_push]\nconfirm = false\n"
        );
        assert!(!staged_path(&target_settings).exists());
    }
}
