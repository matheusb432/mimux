#![cfg(test)]
#![cfg(unix)]

//! Backups before a join are private to this user and never write through a link.

use std::os::unix::fs::PermissionsExt as _;

async fn pool(root: &std::path::Path) -> sqlx::SqlitePool {
    mimux_infra::db::build_runtime_pool(&mimux_infra::db::database_path_in(root))
        .await
        .unwrap()
}

fn mode(path: &std::path::Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[tokio::test]
async fn a_backup_and_its_folder_are_private_to_this_user() {
    let directory = tempfile::tempdir().unwrap();
    let pool = pool(directory.path()).await;
    let database = pool.connect_options().get_filename().to_path_buf();
    let backups = database.parent().unwrap().join("backups");
    std::fs::create_dir(&backups).unwrap();
    std::fs::set_permissions(&backups, std::fs::Permissions::from_mode(0o755)).unwrap();

    let backup = mimux_infra::workspace::backup_database(&pool, "before-join", 1)
        .await
        .unwrap();

    assert_eq!(mode(&backups), 0o700);
    assert_eq!(mode(&backup), 0o600);
    let copy = sqlx::sqlite::SqlitePoolOptions::new()
        .connect_with(sqlx::sqlite::SqliteConnectOptions::new().filename(&backup))
        .await
        .unwrap();
    let integrity: String = sqlx::query_scalar("PRAGMA integrity_check")
        .fetch_one(&copy)
        .await
        .unwrap();
    assert_eq!(integrity, "ok");
}

#[tokio::test]
async fn a_backup_refuses_a_link_at_its_path() {
    let directory = tempfile::tempdir().unwrap();
    let pool = pool(directory.path()).await;
    let database = pool.connect_options().get_filename().to_path_buf();
    let backups = database.parent().unwrap().join("backups");
    std::fs::create_dir(&backups).unwrap();
    let elsewhere = directory.path().join("elsewhere.db");
    std::os::unix::fs::symlink(&elsewhere, backups.join("mimux-before-join-2.db")).unwrap();

    let refused = mimux_infra::workspace::backup_database(&pool, "before-join", 2).await;

    assert!(
        refused
            .as_ref()
            .is_err_and(|error| error.to_string().contains("already exists")),
        "{refused:?}"
    );
    assert!(!elsewhere.exists(), "nothing is written through the link");
}
