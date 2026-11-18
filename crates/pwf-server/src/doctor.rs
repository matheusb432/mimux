use pwf_application::ports::{
    project_store::ProjectStore as _, task_conflict_copies::TaskConflictCopies as _,
    user_settings::UserSettingsReader as _,
};
use pwf_infra::{
    database::{self, MigrationCompatibility},
    obsidian::ObsidianStore,
    project_store::{SqliteProjectStore, replica},
    replication_config,
    user_settings::TomlSettingsStore,
};
use pwf_local_transport::LocalEndpoint;
use pwf_models::{project::HomeDirectory, replication::ReplicationConfig};
use pwf_wire::{
    doctor::{Check, DoctorReport},
    project::ProjectStatusFilter,
};

/// Lists at most this many conflict copies; the count covers the rest.
const CONFLICT_COPIES_LISTED_MAX: usize = 10;

/// Inspects startup prerequisites without creating state, binding IPC or applying migrations.
pub async fn inspect() -> DoctorReport {
    let mut checks = Vec::new();
    checks.push(match TomlSettingsStore::from_environment().load() {
        Ok(_) => Check::pass("settings", "User settings are valid"),
        Err(error) => Check::fail(
            "settings",
            error.to_string(),
            "Correct the setting named in the detail. Colors belong under [colors.task], [colors.project], and [colors.note].",
        ),
    });
    match LocalEndpoint::from_environment() {
        Ok(endpoint) => checks.push(Check::pass(
            "endpoint",
            endpoint.path().display().to_string(),
        )),
        Err(error) => checks.push(Check::fail(
            "endpoint",
            error.to_string(),
            "Correct PWF_RUNTIME_DIR and the runtime directory permissions.",
        )),
    }
    let replication = inspect_replication_config(&mut checks);
    match database::database_path() {
        Ok(path) => {
            checks.push(Check::pass("database", path.display().to_string()));
            let database = inspect_database(&path).await;
            let migrated = database.status == pwf_wire::doctor::CheckStatus::Pass;
            checks.push(database);
            if migrated {
                checks.extend(inspect_shared_state(&path, replication.as_ref()).await);
            }
        }
        Err(error) => checks.push(Check::fail(
            "database",
            format!("{error:#}"),
            "Correct PWF_DATABASE_PATH or the platform data directory.",
        )),
    }
    DoctorReport {
        version: env!("CARGO_PKG_VERSION").into(),
        checks,
    }
}

fn inspect_replication_config(checks: &mut Vec<Check>) -> Option<ReplicationConfig> {
    let loaded = replication_config::replication_config_path().and_then(|path| {
        replication_config::load_replication_config(&path).map(|config| (path, config))
    });
    match loaded {
        Ok((path, None)) => {
            checks.push(Check::pass(
                "replication",
                format!("Standalone; {} does not exist", path.display()),
            ));
            None
        }
        Ok((_, Some(config))) => {
            let peers = config
                .peers()
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", ");
            let seed = config
                .seed_from()
                .map_or_default(|seed| format!(", seeded from {seed}"));
            checks.push(Check::pass(
                "replication",
                format!("Box {} follows {peers}{seed}", config.box_name()),
            ));
            Some(config)
        }
        Err(error) => {
            checks.push(Check::fail(
                "replication",
                error.to_string(),
                "Correct replication.toml; until then the server serves standalone.",
            ));
            None
        }
    }
}

/// Reports peers that have not completed a first sync and conflict copies left in task
/// directories, reading the database without changing it.
async fn inspect_shared_state(
    path: &std::path::Path,
    replication: Option<&ReplicationConfig>,
) -> Vec<Check> {
    let pool = match database::build_read_only_pool(path).await {
        Ok(pool) => pool,
        Err(error) => {
            return vec![Check::fail(
                "database access",
                format!("{error:#}"),
                "Check database permissions and whether another process holds a lock.",
            )];
        }
    };
    let mut checks = Vec::new();
    if let Some(config) = replication {
        checks.push(inspect_peers(&pool, config).await);
    }
    checks.push(inspect_conflict_copies(&pool).await);
    pool.close().await;
    checks
}

async fn inspect_peers(pool: &sqlx::SqlitePool, config: &ReplicationConfig) -> Check {
    let synced = match replica::first_synced_peers(pool).await {
        Ok(synced) => synced,
        Err(error) => {
            return Check::fail(
                "replication peers",
                format!("{error:#}"),
                "Check the database; replication records each peer's first sync there.",
            );
        }
    };
    let waiting = config
        .peers()
        .iter()
        .filter(|peer| !synced.contains(*peer))
        .map(ToString::to_string)
        .collect::<Vec<_>>();
    if waiting.is_empty() {
        return Check::pass("replication peers", "Every peer has completed a first sync");
    }
    let seed_waiting = config
        .seed_from()
        .is_some_and(|seed| !synced.contains(seed));
    Check::warning(
        "replication peers",
        format!("No completed sync yet with {}", waiting.join(", ")),
        if seed_waiting {
            "Connect the seed peer; its first sync replaces this box's rows from before replication."
        } else {
            "Connect the peer so that the servers can sync; the server logs report its state."
        },
    )
}

async fn inspect_conflict_copies(pool: &sqlx::SqlitePool) -> Check {
    let Some(home) = directories::BaseDirs::new()
        .map(|directories| HomeDirectory::new(directories.home_dir().to_path_buf()))
    else {
        return Check::warning(
            "conflict copies",
            "Cannot resolve the home directory",
            "Set HOME so that task directories can be inspected.",
        );
    };
    let projects = match SqliteProjectStore::new(pool.clone())
        .list_projects(ProjectStatusFilter::IncludingPaused)
        .await
    {
        Ok(projects) => projects,
        Err(error) => {
            return Check::fail(
                "conflict copies",
                error.to_string(),
                "Check the database; the registry lists the task directories to inspect.",
            );
        }
    };
    let store = ObsidianStore::new(home);
    let mut copies = Vec::new();
    for project in &projects {
        // Unreadable directories are reported by task commands; this check only finds copies.
        if let Ok(found) = store.list_task_conflict_copies(project) {
            copies.extend(
                found
                    .into_iter()
                    .map(|copy| copy.locator.as_path().display().to_string()),
            );
        }
    }
    if copies.is_empty() {
        return Check::pass("conflict copies", "No task conflict copies");
    }
    let total = copies.len();
    copies.truncate(CONFLICT_COPIES_LISTED_MAX);
    let more = total - copies.len();
    let listed = copies.join(", ");
    Check::warning(
        "conflict copies",
        if more == 0 {
            format!("{total} task conflict copies: {listed}")
        } else {
            format!("{total} task conflict copies: {listed}, and {more} more")
        },
        "Copies holding a different task are renumbered automatically; merge the edits of the others into their task file by hand, then delete the copy.",
    )
}

async fn inspect_database(path: &std::path::Path) -> Check {
    match path.try_exists() {
        Ok(false) => {
            return Check::warning(
                "migrations",
                "Database has not been created",
                "Start the server to initialize the database.",
            );
        }
        Err(error) => {
            return Check::fail(
                "database access",
                error.to_string(),
                "Check the database path and directory permissions.",
            );
        }
        Ok(true) => {}
    }
    let pool = match database::build_read_only_pool(path).await {
        Ok(pool) => pool,
        Err(error) => {
            return Check::fail(
                "database access",
                format!("{error:#}"),
                "Check database permissions and whether another process holds a lock.",
            );
        }
    };
    let result = database::check_database_compatible(&pool).await;
    pool.close().await;
    match result {
        Ok(MigrationCompatibility::Compatible { pending: 0 }) => Check::pass(
            "migrations",
            "Applied migrations match this server's embedded catalog",
        ),
        Ok(MigrationCompatibility::Compatible { pending }) => Check::warning(
            "migrations",
            format!("{pending} migration(s) pending"),
            "Start the server to apply pending migrations.",
        ),
        Ok(MigrationCompatibility::Incompatible { reason }) => Check::fail(
            "migrations",
            reason,
            "Use a server release compatible with this database's migration history, or a reviewed migration recovery. Do not delete the database or rewrite its migration ledger.",
        ),
        Err(error) => Check::fail(
            "database access",
            format!("{error:#}"),
            "Check database permissions, its migration table and whether another process holds a lock.",
        ),
    }
}

#[cfg(test)]
mod tests {
    use pwf_wire::doctor::CheckStatus;

    use super::*;

    #[tokio::test]
    async fn offline_check_rejects_incompatible_history_without_repairing_it() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("pwf.sqlite3");
        let pool = database::build_migration_pool(&path).await.unwrap();
        database::migrate_database(&pool).await.unwrap();
        sqlx::query("UPDATE _sqlx_migrations SET checksum = X'00'")
            .execute(&pool)
            .await
            .unwrap();
        pool.close().await;
        let before = std::fs::read(&path).unwrap();
        let check = inspect_database(&path).await;
        assert_eq!(check.status, CheckStatus::Fail);
        assert!(check.detail.contains("migration 0 checksum"));
        assert!(check.action.as_deref().unwrap().contains("compatible"));
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }

    #[tokio::test]
    async fn conflict_copies_in_task_directories_are_reported() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("pwf.sqlite3");
        let pool = database::build_migration_pool(&path).await.unwrap();
        database::migrate_database(&pool).await.unwrap();
        pool.close().await;
        let tasks = directory.path().join("tasks");
        std::fs::create_dir(&tasks).unwrap();
        let pool = database::build_pool(&path).await.unwrap();
        SqliteProjectStore::new(pool.clone())
            .add_project(
                pwf_wire::project::ProjectFields {
                    id: "FOO".parse().unwrap(),
                    title: pwf_models::project::ProjectName::try_new("foo").unwrap(),
                    source: None,
                    tasks: pwf_models::project::ProjectTasks::new(
                        pwf_models::project::ProjectTasksKind::Directory,
                        pwf_models::project::ProjectTasksPath::try_new(tasks.to_string_lossy())
                            .unwrap(),
                    ),
                    obsidian_vault: None,
                    snapshot_enabled: false,
                },
                &HomeDirectory::new(directory.path().to_path_buf()),
            )
            .await
            .unwrap();
        assert_eq!(
            inspect_conflict_copies(&pool).await.status,
            CheckStatus::Pass
        );
        let task = "---\nid: FOO-0001\ntitle: Task\nstatus: active\n---\n";
        std::fs::write(tasks.join("FOO-0001.md"), task).unwrap();
        let copy = tasks.join("FOO-0001.sync-conflict-20261024-153012-ABCDEF7.md");
        std::fs::write(&copy, task.replace("Task", "Edited")).unwrap();

        let check = inspect_conflict_copies(&pool).await;

        assert_eq!(check.status, CheckStatus::Warning);
        assert!(check.detail.contains(&copy.display().to_string()));
    }

    #[tokio::test]
    async fn offline_check_accepts_pending_migrations_without_applying_them() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("pwf.sqlite3");
        let pool = database::build_pool(&path).await.unwrap();
        pool.close().await;
        let before = std::fs::read(&path).unwrap();
        let check = inspect_database(&path).await;
        assert_eq!(check.status, CheckStatus::Warning);
        assert!(check.detail.contains("pending"));
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }
}
