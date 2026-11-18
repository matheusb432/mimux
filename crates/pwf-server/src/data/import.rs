use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read as _, Write as _},
    path::{Path, PathBuf},
};

use anyhow::{Context as _, ensure};
use atomic_write_file::AtomicWriteFile;
use pwf_application::ports::user_settings::UserSettingsReader as _;
use pwf_infra::{database::snapshot, user_settings::TomlSettingsStore};
use serde::{Deserialize, Serialize};

use super::{SNAPSHOT_DATABASE_FILE_NAME, SNAPSHOT_SETTINGS_FILE_NAMES, StagedSnapshot};

const JOURNAL_FILE_NAME: &str = "journal.json";
const STAGED_MANIFEST_FILE_NAME: &str = "staged.json";
const DATABASE_COMPANION_SUFFIXES: [&str; 3] = ["-wal", "-shm", "-journal"];

struct ImportPaths {
    database: PathBuf,
    staged: PathBuf,
    backup: PathBuf,
}

impl ImportPaths {
    fn new(database: &Path) -> io::Result<Self> {
        let database = std::path::absolute(database)?;
        Ok(Self {
            staged: with_suffix(&database, ".import"),
            backup: with_suffix(&database, ".import-backup"),
            database,
        })
    }

    fn lock(&self) -> anyhow::Result<File> {
        create_parent(&self.database)?;
        let path = with_suffix(&self.database, ".import-lock");
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .with_context(|| format!("opening import lock {}", path.display()))?;
        file.try_lock()
            .context("another data import is in progress")?;
        Ok(file)
    }
}

pub(super) fn lock_for_export(database: &Path) -> anyhow::Result<File> {
    let paths = ImportPaths::new(database)?;
    let lock = paths.lock()?;
    ensure!(
        !paths.backup.try_exists()?,
        "start pwf-server to recover the interrupted import before exporting"
    );
    Ok(lock)
}

#[derive(Deserialize, Serialize)]
struct StagedManifest {
    source: PathBuf,
}

#[derive(Deserialize, Serialize)]
struct ImportJournal {
    finished: bool,
    files: Vec<OriginalFile>,
}

#[derive(Deserialize, Serialize)]
struct OriginalFile {
    target: PathBuf,
    backup: Option<PathBuf>,
}

struct Replacement {
    target: PathBuf,
    file: Option<AtomicWriteFile>,
}

impl Replacement {
    fn publish(self) -> anyhow::Result<()> {
        match self.file {
            Some(file) => file.commit(),
            None => remove_file_if_present(&self.target),
        }
        .with_context(|| format!("publishing imported file {}", self.target.display()))?;
        sync_parent(&self.target)?;
        Ok(())
    }
}

pub(super) async fn stage(source: &Path, database: &Path) -> anyhow::Result<StagedSnapshot> {
    super::read_manifest(source)?;
    let paths = ImportPaths::new(database)?;
    let _lock = paths.lock()?;
    ensure!(
        !paths.backup.try_exists()?,
        "an interrupted import needs recovery; start pwf-server before importing again ({})",
        paths.backup.display()
    );
    let source = source
        .canonicalize()
        .context("resolving snapshot directory")?;
    ensure!(
        !source.starts_with(&paths.staged),
        "the import source cannot be its staging directory"
    );
    discard_staged(&paths.staged)?;
    fs::create_dir(&paths.staged)?;
    sync_parent(&paths.staged)?;
    let result = stage_files(&source, &paths.staged).await;
    if result.is_err() {
        let _ = fs::remove_dir_all(&paths.staged);
    }
    result
}

async fn stage_files(source: &Path, staged: &Path) -> anyhow::Result<StagedSnapshot> {
    for name in SNAPSHOT_SETTINGS_FILE_NAMES {
        let source = source.join(name);
        if regular_file_exists(&source)? {
            copy_synced(&source, &staged.join(name))?;
        }
    }
    TomlSettingsStore::new(Some(staged.join("config.toml")))
        .load()
        .context("validating imported user settings")?;
    let (snapshot_schema_version, schema_version) = snapshot::stage_snapshot(
        &source.join(SNAPSHOT_DATABASE_FILE_NAME),
        &staged.join(SNAPSHOT_DATABASE_FILE_NAME),
    )
    .await?;
    OpenOptions::new()
        .write(true)
        .open(staged.join(SNAPSHOT_DATABASE_FILE_NAME))?
        .sync_all()?;
    write_json(
        &staged.join(STAGED_MANIFEST_FILE_NAME),
        &StagedManifest {
            source: source.to_path_buf(),
        },
    )?;
    Ok(StagedSnapshot {
        snapshot_schema_version,
        schema_version,
    })
}

pub(super) fn finish(source: &Path, database: &Path, config: Option<&Path>) -> anyhow::Result<()> {
    let paths = ImportPaths::new(database)?;
    let _lock = paths.lock()?;
    recover_locked(&paths)?;
    let manifest: StagedManifest = read_json(&paths.staged.join(STAGED_MANIFEST_FILE_NAME))?;
    ensure!(
        source
            .canonicalize()
            .context("resolving snapshot directory")?
            == manifest.source,
        "the staged import belongs to a different snapshot"
    );
    let (mut journal, replacements) = prepare(&paths, config)?;
    let published = replacements
        .into_iter()
        .try_for_each(Replacement::publish)
        .and_then(|()| {
            journal.finished = true;
            write_json(&paths.backup.join(JOURNAL_FILE_NAME), &journal)
        });
    if let Err(error) = published {
        return match recover_locked(&paths) {
            Ok(()) => Err(error).context("import interrupted; recovery completed"),
            Err(recovery) => Err(error).context(format!(
                "import failed and rollback is incomplete: {recovery:#}; originals retained at {}",
                paths.backup.display()
            )),
        };
    }
    cleanup_finished(&paths).context("import committed, but recovery-file cleanup failed")
}

fn prepare(
    paths: &ImportPaths,
    config: Option<&Path>,
) -> anyhow::Result<(ImportJournal, Vec<Replacement>)> {
    ensure!(
        regular_file_exists(&paths.staged.join(SNAPSHOT_DATABASE_FILE_NAME))?,
        "the staged database is missing"
    );
    TomlSettingsStore::new(Some(paths.staged.join("config.toml")))
        .load()
        .context("validating staged user settings")?;
    let mut targets = vec![(
        paths.database.clone(),
        Some(paths.staged.join(SNAPSHOT_DATABASE_FILE_NAME)),
    )];
    targets.extend(
        DATABASE_COMPANION_SUFFIXES.map(|suffix| (with_suffix(&paths.database, suffix), None)),
    );
    for name in SNAPSHOT_SETTINGS_FILE_NAMES {
        let staged = paths.staged.join(name);
        if regular_file_exists(&staged)? {
            let target = config
                .context("resolving the user settings path for import")?
                .with_file_name(name);
            targets.push((std::path::absolute(target)?, Some(staged)));
        }
    }
    fs::create_dir(&paths.backup)?;
    sync_parent(&paths.backup)?;
    let mut journal = ImportJournal {
        finished: false,
        files: Vec::new(),
    };
    let prepared = (|| {
        let mut replacements = Vec::new();
        for (index, (target, source)) in targets.into_iter().enumerate() {
            create_parent(&target)?;
            let backup = if regular_file_exists(&target)? {
                let backup = paths.backup.join(index.to_string());
                copy_synced(&target, &backup)?;
                Some(backup)
            } else {
                None
            };
            let file = source
                .as_deref()
                .map(|source| replacement(source, &target))
                .transpose()?;
            replacements.push(Replacement {
                target: target.clone(),
                file,
            });
            journal.files.push(OriginalFile { target, backup });
        }
        write_json(&paths.backup.join(JOURNAL_FILE_NAME), &journal)?;
        Ok(replacements)
    })();
    match prepared {
        Ok(replacements) => Ok((journal, replacements)),
        Err(error) => {
            let _ = fs::remove_dir_all(&paths.backup);
            Err(error)
        }
    }
}

pub(super) fn recover(database: &Path) -> anyhow::Result<()> {
    let paths = ImportPaths::new(database)?;
    if !paths.backup.try_exists()? {
        return Ok(());
    }
    let _lock = paths.lock()?;
    recover_locked(&paths)
}

fn recover_locked(paths: &ImportPaths) -> anyhow::Result<()> {
    if !paths.backup.try_exists()? {
        return Ok(());
    }
    let journal_path = paths.backup.join(JOURNAL_FILE_NAME);
    if !journal_path.try_exists()? {
        fs::remove_dir_all(&paths.backup).context("removing incomplete import preparation")?;
        return Ok(());
    }
    let mut journal: ImportJournal = read_json(&journal_path)?;
    if !journal.finished {
        for original in &journal.files {
            match &original.backup {
                Some(backup) => replacement(backup, &original.target)?.commit()?,
                None => remove_file_if_present(&original.target)?,
            }
            sync_parent(&original.target)?;
        }
        journal.finished = true;
        write_json(&journal_path, &journal)?;
    }
    cleanup_finished(paths)
}

fn cleanup_finished(paths: &ImportPaths) -> anyhow::Result<()> {
    discard_staged(&paths.staged)?;
    fs::remove_dir_all(&paths.backup)?;
    sync_parent(&paths.backup)?;
    Ok(())
}

fn replacement(source: &Path, target: &Path) -> anyhow::Result<AtomicWriteFile> {
    let mut file = AtomicWriteFile::open(target)
        .with_context(|| format!("preparing imported file {}", target.display()))?;
    let source_file = File::open(source)?;
    let metadata = source_file.metadata()?;
    ensure!(
        metadata.is_file(),
        "expected a regular file: {}",
        source.display()
    );
    let copied = io::copy(&mut source_file.take(metadata.len()), &mut file)?;
    ensure!(
        copied == metadata.len(),
        "import file changed while copying: {}",
        source.display()
    );
    file.set_permissions(metadata.permissions())?;
    file.sync_all()?;
    Ok(file)
}

fn regular_file_exists(path: &Path) -> anyhow::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            ensure!(
                metadata.is_file(),
                "expected a regular file: {}",
                path.display()
            );
            Ok(true)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error).with_context(|| format!("reading file {}", path.display())),
    }
}

fn copy_synced(source: &Path, target: &Path) -> anyhow::Result<()> {
    let source_file = File::open(source)?;
    let metadata = source_file.metadata()?;
    ensure!(
        metadata.is_file(),
        "expected a regular file: {}",
        source.display()
    );
    let mut target_file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(target)
        .with_context(|| format!("copying {} to {}", source.display(), target.display()))?;
    let copied = io::copy(&mut source_file.take(metadata.len()), &mut target_file)?;
    ensure!(
        copied == metadata.len(),
        "import file changed while copying: {}",
        source.display()
    );
    target_file.set_permissions(metadata.permissions())?;
    target_file.sync_all()?;
    sync_parent(target)?;
    Ok(())
}

fn create_parent(path: &Path) -> anyhow::Result<()> {
    let parent = path
        .parent()
        .context("import file has no parent directory")?;
    fs::create_dir_all(parent)
        .with_context(|| format!("creating import directory {}", parent.display()))
}

fn sync_parent(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    if let Some(parent) = path.parent() {
        File::open(parent)?.sync_all()?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

fn write_json(path: &Path, value: &impl Serialize) -> anyhow::Result<()> {
    let mut file = AtomicWriteFile::open(path)?;
    file.write_all(&serde_json::to_vec(value)?)?;
    file.commit()?;
    sync_parent(path)?;
    Ok(())
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> anyhow::Result<T> {
    let file =
        File::open(path).with_context(|| format!("reading import state {}", path.display()))?;
    serde_json::from_reader(file.take(64 * 1024))
        .with_context(|| format!("decoding import state {}", path.display()))
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut path = path.as_os_str().to_os_string();
    path.push(suffix);
    path.into()
}

fn remove_file_if_present(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

fn discard_staged(path: &Path) -> anyhow::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
    .with_context(|| format!("removing staged import {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn staged_fixture(root: &Path) -> anyhow::Result<(ImportPaths, PathBuf)> {
        let paths = ImportPaths::new(&root.join("pwf.sqlite3"))?;
        fs::write(&paths.database, "original database")?;
        for suffix in DATABASE_COMPANION_SUFFIXES {
            fs::write(with_suffix(&paths.database, suffix), suffix)?;
        }
        let config = root.join("settings/config.toml");
        create_parent(&config)?;
        fs::write(&config, "default_priority = 'high'\n")?;
        fs::create_dir(&paths.staged)?;
        fs::write(
            paths.staged.join(SNAPSHOT_DATABASE_FILE_NAME),
            "imported database",
        )?;
        fs::write(
            paths.staged.join("config.toml"),
            "default_priority = 'low'\n",
        )?;
        fs::write(
            paths.staged.join("titles.toml"),
            "[task]\nseparator = ' '\n",
        )?;
        Ok((paths, config))
    }

    fn assert_original(paths: &ImportPaths, config: &Path) -> anyhow::Result<()> {
        assert_eq!(fs::read_to_string(&paths.database)?, "original database");
        for suffix in DATABASE_COMPANION_SUFFIXES {
            assert_eq!(
                fs::read_to_string(with_suffix(&paths.database, suffix))?,
                suffix
            );
        }
        assert_eq!(fs::read_to_string(config)?, "default_priority = 'high'\n");
        assert!(!config.with_file_name("titles.toml").exists());
        Ok(())
    }

    #[test]
    fn interrupted_import_restores_every_file_at_each_publication_boundary() -> anyhow::Result<()> {
        for published in 0..=6 {
            let root = tempfile::tempdir()?;
            let (paths, config) = staged_fixture(root.path())?;
            let (_, replacements) = prepare(&paths, Some(&config))?;
            for replacement in replacements.into_iter().take(published) {
                replacement.publish()?;
            }
            recover(&paths.database)?;
            assert_original(&paths, &config)?;
            assert!(!paths.backup.exists());
            assert!(!paths.staged.exists());
            fs::write(&paths.database, "later user data")?;
            recover(&paths.database)?;
            assert_eq!(fs::read_to_string(&paths.database)?, "later user data");
        }
        Ok(())
    }

    #[test]
    fn completed_import_recovery_keeps_the_imported_files() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let (paths, config) = staged_fixture(root.path())?;
        let (mut journal, replacements) = prepare(&paths, Some(&config))?;
        for replacement in replacements {
            replacement.publish()?;
        }
        journal.finished = true;
        write_json(&paths.backup.join(JOURNAL_FILE_NAME), &journal)?;
        recover(&paths.database)?;
        assert_eq!(fs::read_to_string(&paths.database)?, "imported database");
        assert_eq!(fs::read_to_string(config)?, "default_priority = 'low'\n");
        for suffix in DATABASE_COMPANION_SUFFIXES {
            assert!(!with_suffix(&paths.database, suffix).exists());
        }
        assert!(!paths.backup.exists());
        Ok(())
    }

    #[test]
    fn failed_import_recovery_retains_originals_and_can_be_retried() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let (paths, config) = staged_fixture(root.path())?;
        let (_, replacements) = prepare(&paths, Some(&config))?;
        for replacement in replacements.into_iter().take(4) {
            replacement.publish()?;
        }
        fs::remove_file(&config)?;
        fs::create_dir(&config)?;
        assert!(recover(&paths.database).is_err());
        assert!(paths.backup.join(JOURNAL_FILE_NAME).is_file());
        assert_eq!(
            fs::read_to_string(paths.backup.join("0"))?,
            "original database"
        );
        fs::remove_dir(&config)?;
        recover(&paths.database)?;
        assert_original(&paths, &config)
    }

    #[tokio::test]
    async fn invalid_import_settings_are_rejected_before_any_live_mutation() -> anyhow::Result<()> {
        for name in SNAPSHOT_SETTINGS_FILE_NAMES {
            let root = tempfile::tempdir()?;
            let source = root.path().join("snapshot");
            fs::create_dir(&source)?;
            write_json(
                &source.join(super::super::SNAPSHOT_MANIFEST_FILE_NAME),
                &serde_json::json!({"application": "pwf", "format_version": 1, "schema_version": 0}),
            )?;
            fs::write(source.join(name), "unknown_setting = true\n")?;
            let database = root.path().join("pwf.sqlite3");
            fs::write(&database, "original database")?;
            let error = stage(&source, &database).await.err().unwrap();
            assert!(format!("{error:#}").contains("validating imported user settings"));
            assert_eq!(fs::read_to_string(&database)?, "original database");
            assert!(!ImportPaths::new(&database)?.staged.exists());
        }
        Ok(())
    }

    #[tokio::test]
    async fn import_uses_the_validated_settings_copy_and_preserves_unsupplied_settings()
    -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let source = root.path().join("snapshot");
        fs::create_dir(&source)?;
        let pool =
            pwf_infra::database::build_migration_pool(&source.join(SNAPSHOT_DATABASE_FILE_NAME))
                .await?;
        pwf_infra::database::migrate_database(&pool).await?;
        pool.close().await;
        write_json(
            &source.join(super::super::SNAPSHOT_MANIFEST_FILE_NAME),
            &serde_json::json!({"application": "pwf", "format_version": 1, "schema_version": 0}),
        )?;
        fs::write(source.join("titles.toml"), "[task]\nseparator = ' '\n")?;
        let session = "agent = 'claude'\nmodel = 'opus'\neffort = 'xhigh'\n";
        fs::write(source.join("session.toml"), session)?;
        fs::write(source.join("running.toml"), "color = '#F28500'\n")?;
        let database = root.path().join("pwf.sqlite3");
        stage(&source, &database).await?;
        fs::write(source.join("titles.toml"), "invalid setting")?;
        fs::write(source.join("session.toml"), "invalid setting")?;
        fs::write(source.join("running.toml"), "invalid setting")?;
        let config = root.path().join("settings/config.toml");
        create_parent(&config)?;
        fs::write(&config, "default_priority = 'high'\n")?;
        finish(&source, &database, Some(&config))?;
        assert_eq!(fs::read_to_string(&config)?, "default_priority = 'high'\n");
        assert_eq!(
            fs::read_to_string(config.with_file_name("titles.toml"))?,
            "[task]\nseparator = ' '\n"
        );
        assert_eq!(
            fs::read_to_string(config.with_file_name("session.toml"))?,
            session
        );
        assert_eq!(
            fs::read_to_string(config.with_file_name("running.toml"))?,
            "color = '#F28500'\n"
        );
        let pool = pwf_infra::database::build_read_only_pool(&database).await?;
        pwf_infra::database::check_database_ready(&pool).await?;
        pool.close().await;
        Ok(())
    }
}
