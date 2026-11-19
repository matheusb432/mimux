//! Core's catalog and the git catalog, as the application's migrator applies them, in private test
//! databases: the git catalog's capture triggers write core's replica tables.
#![allow(
    clippy::unwrap_used,
    reason = "test fixtures report setup failures by panicking"
)]

use std::sync::LazyLock;

use sqlx::{Connection as _, SqliteConnection, migrate::Migrator, sqlite::SqliteConnectOptions};

/// Core's catalog and the git catalog as one migrator under core's ledger, for databases a test
/// creates; mimux-migrator applies the same catalogs in production.
static FIXTURE_MIGRATOR: LazyLock<Migrator> = LazyLock::new(|| {
    let core = sqlx::migrate!("../mimux-migrator/migrations");
    let git = sqlx::migrate!("../mimux-migrator/migrations_git");
    let offset = core
        .iter()
        .map(|migration| migration.version)
        .max()
        .unwrap_or(0);
    let migrations = core
        .iter()
        .cloned()
        .chain(git.iter().cloned().map(|mut migration| {
            migration.version += offset;
            migration
        }))
        .collect::<Vec<_>>();
    Migrator {
        migrations: std::borrow::Cow::Owned(migrations),
        ..Migrator::DEFAULT
    }
});

/// Applies core's catalog and then the git catalog to `connection`, each in version order.
///
/// # Panics
///
/// Panics when a migration fails.
pub async fn apply_git_catalog(connection: &mut SqliteConnection) {
    FIXTURE_MIGRATOR.run(connection).await.unwrap();
}

/// Opens a private in-memory database that holds core's catalog and the git catalog.
///
/// # Panics
///
/// Panics when the database cannot open or the catalogs fail to apply.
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
