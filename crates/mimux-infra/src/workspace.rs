//! The workspace store: each life of a store takes a random incarnation, and a peer's records
//! apply through [`store::SqliteWorkspaceStore`].

mod apply;
pub mod store;

use anyhow::Context as _;
use mimux_models::workspace::WorkspaceStoreIncarnation;

/// A random incarnation for a workspace store that starts another life.
pub fn random_incarnation() -> anyhow::Result<WorkspaceStoreIncarnation> {
    let mut bytes = [0; 8];
    getrandom::fill(&mut bytes).context("generating a workspace store incarnation")?;
    Ok(WorkspaceStoreIncarnation::new(u64::from_be_bytes(bytes)))
}

/// Copies the database whole into `backups` beside it, as one consistent snapshot, named for
/// `label` and the second it was taken; returns the copy's path. The folder and the copy are
/// private to this user, since the copy holds every paired device's credential hash, and the copy
/// is created afresh, so nothing already at its path, a link included, is followed or replaced.
pub async fn backup_database(
    pool: &sqlx::SqlitePool,
    label: &str,
    now_unix_seconds: i64,
) -> anyhow::Result<std::path::PathBuf> {
    let database = pool.connect_options().get_filename().to_path_buf();
    let directory = database
        .parent()
        .context("the database has no directory")?
        .join("backups");
    create_private_directory(&directory)
        .with_context(|| format!("creating {}", directory.display()))?;
    let backup = directory.join(format!("mimux-{label}-{now_unix_seconds}.db"));
    match create_private_file(&backup) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            anyhow::bail!("{} already exists; try again in a second", backup.display())
        }
        Err(error) => {
            return Err(error).with_context(|| format!("creating {}", backup.display()));
        }
    }
    let path = backup
        .to_str()
        .with_context(|| format!("backup path is not valid UTF-8: {}", backup.display()))?
        .to_owned();
    // VACUUM INTO writes into an empty file that exists, keeping its permissions.
    let vacuumed = sqlx::query("VACUUM INTO ?1").bind(path).execute(pool).await;
    if let Err(error) = vacuumed {
        let _ = std::fs::remove_file(&backup);
        return Err(error)
            .with_context(|| format!("backing up the database to {}", backup.display()));
    }
    Ok(backup)
}

fn create_private_directory(directory: &std::path::Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _};
        builder.mode(0o700);
        builder.create(directory)?;
        // A folder an earlier build made keeps its looser mode until tightened.
        std::fs::set_permissions(directory, std::fs::Permissions::from_mode(0o700))
    }
    #[cfg(not(unix))]
    {
        builder.create(directory)
    }
}

fn create_private_file(path: &std::path::Path) -> std::io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    options.open(path).map(drop)
}
