#![cfg(test)]

//! Upgrading drops the saved tabs of projects' tool tabs, which gave way to each session's tool
//! companions, and keeps every other tab, another project's tab whose name a tool tab would take
//! included.

use std::path::Path;

const MIGRATIONS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../mimux-migrator/migrations");
/// The last migration before tool tabs go.
const TOOL_TABS_PREVIOUS: i64 = 25;

#[tokio::test]
async fn upgrading_drops_tool_tabs_and_keeps_other_tabs() {
    let directory = tempfile::tempdir().unwrap();
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            sqlx::sqlite::SqliteConnectOptions::new()
                .filename(directory.path().join("mimux.db"))
                .create_if_missing(true)
                .foreign_keys(true),
        )
        .await
        .unwrap();
    let mut migrator = sqlx::migrate::Migrator::new(Path::new(MIGRATIONS))
        .await
        .unwrap();
    let every_migration = migrator.migrations.clone();
    migrator.migrations = every_migration
        .iter()
        .filter(|migration| migration.version <= TOOL_TABS_PREVIOUS)
        .cloned()
        .collect::<Vec<_>>()
        .into();
    migrator.run(&pool).await.unwrap();
    sqlx::raw_sql(
        "INSERT INTO project (project_id, display_name, directory, mux_session_name) VALUES \
            ('MUX', 'Mimux', '/projects/mimux', 'mimux'), \
            ('MXG', 'Mimux gtl', '/projects/mimux-gtl', 'mimux-gtl'); \
         INSERT INTO project_terminal_tab (project_id, host, session_name, position) VALUES \
            ('MUX', 'tower', 'mimux', 0), ('MUX', 'tower', 'mimux-pwf', 1), \
            ('MUX', 'gus', 'mimux-gtl', 2), ('MUX', 'tower', 'mimux-2', 3), \
            ('MXG', 'tower', 'mimux-gtl', 0);",
    )
    .execute(&pool)
    .await
    .unwrap();

    migrator.migrations = every_migration;
    migrator.run(&pool).await.unwrap();

    let tabs: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT project_id, host, session_name FROM project_terminal_tab \
         ORDER BY project_id, position",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    let tab = |project: &str, host: &str, session: &str| {
        (project.to_owned(), host.to_owned(), session.to_owned())
    };
    assert_eq!(
        tabs,
        [
            tab("MUX", "tower", "mimux"),
            tab("MUX", "tower", "mimux-2"),
            tab("MXG", "tower", "mimux-gtl"),
        ]
    );
}
