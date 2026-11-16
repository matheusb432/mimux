#![cfg(test)]

//! The application database: its migrations, schema constraints, and connection pools.

use std::path::Path;

async fn migrated_pool(root: &Path) -> sqlx::SqlitePool {
    let database_path = mimux_infra::db::database_path_in(root);
    let migration_pool = mimux_infra::db::build_migration_pool(&database_path)
        .await
        .unwrap();
    mimux_infra::db::migrate_database(&database_path, &migration_pool)
        .await
        .unwrap();
    migration_pool.close().await;
    let runtime_pool = mimux_infra::db::build_runtime_pool(&database_path)
        .await
        .unwrap();
    mimux_infra::db::check_database_ready(&runtime_pool)
        .await
        .unwrap();
    runtime_pool
}

async fn assert_sql_rejected(pool: &sqlx::SqlitePool, statement: &'static str) {
    assert!(
        sqlx::query(statement).execute(pool).await.is_err(),
        "statement unexpectedly succeeded: {statement}"
    );
}

async fn insert_project(pool: &sqlx::SqlitePool, project_id: &str) {
    let normalized = project_id.to_ascii_lowercase();
    sqlx::query(
        "INSERT INTO project (project_id, display_name, directory, mux_session_name) \
         VALUES (?1, ?2, ?3, ?2)",
    )
    .bind(project_id)
    .bind(&normalized)
    .bind(format!("/projects/{normalized}"))
    .execute(pool)
    .await
    .unwrap();
}

mod lifecycle;
mod profiles;
mod terminal_actions;
mod upgrades;
