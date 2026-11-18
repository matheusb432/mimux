//! The git catalog, as the application's migrator applies it, in private test databases.
#![allow(
    clippy::unwrap_used,
    reason = "test fixtures report setup failures by panicking"
)]

use sqlx::{AssertSqlSafe, Connection as _, SqliteConnection, sqlite::SqliteConnectOptions};

const GIT_CATALOG_DIRECTORY: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../mimux-migrator/migrations_git"
);

/// Applies every migration in the git catalog to `connection`, in version order.
///
/// # Panics
///
/// Panics when the catalog is unreadable or a migration fails.
pub async fn apply_git_catalog(connection: &mut SqliteConnection) {
    let mut migrations = std::fs::read_dir(GIT_CATALOG_DIRECTORY)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "sql"))
        .collect::<Vec<_>>();
    migrations.sort();
    assert!(!migrations.is_empty(), "the git catalog has no migrations");
    for migration in migrations {
        let script = std::fs::read_to_string(&migration).unwrap();
        sqlx::raw_sql(AssertSqlSafe(script))
            .execute(&mut *connection)
            .await
            .map_err(|error| format!("applying {}: {error}", migration.display()))
            .unwrap();
    }
}

/// Opens a private in-memory database that holds the git catalog.
///
/// # Panics
///
/// Panics when the database cannot open or the catalog fails to apply.
pub async fn git_catalog_connection() -> SqliteConnection {
    let mut connection = SqliteConnection::connect_with(
        &SqliteConnectOptions::new()
            .in_memory(true)
            .foreign_keys(true),
    )
    .await
    .unwrap();
    apply_git_catalog(&mut connection).await;
    connection
}
