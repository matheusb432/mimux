//! The capture convention every module's migrations follow: each replicated table carries
//! triggers named `<table>_replica_<write>` that insert the records a write changes into
//! `replica_touch`, and an update trigger that names its columns stamps only for those. Each
//! module's capture tests read the triggers through these, so a table added without them fails
//! there rather than replicating silently in part.

use std::collections::BTreeMap;

use anyhow::Context as _;

/// What separates a stamping trigger's table from the write it stamps, as in
/// `profile_replica_insert`.
pub const STAMPING_TRIGGER_INFIX: &str = "_replica_";

/// The name of the trigger that stamps `write` on `table`.
#[must_use]
pub fn stamping_trigger_name(table: &str, write: &str) -> String {
    format!("{table}{STAMPING_TRIGGER_INFIX}{write}")
}

/// Each stamping trigger in the database, as its table and name.
pub async fn stamping_triggers(pool: &sqlx::SqlitePool) -> anyhow::Result<Vec<(String, String)>> {
    sqlx::query_as(
        "SELECT tbl_name, name FROM sqlite_master \
         WHERE type = 'trigger' AND name GLOB ?1 ORDER BY tbl_name, name",
    )
    .bind(format!("*{STAMPING_TRIGGER_INFIX}*"))
    .fetch_all(pool)
    .await
    .context("listing the stamping triggers")
}

/// The columns each table's column-filtered update triggers stamp, by table.
pub async fn stamped_columns(
    pool: &sqlx::SqlitePool,
) -> anyhow::Result<BTreeMap<String, Vec<String>>> {
    let filtered: Vec<(String, String)> = sqlx::query_as(
        "SELECT tbl_name, sql FROM sqlite_master \
         WHERE type = 'trigger' AND name GLOB ?1 AND sql LIKE '%UPDATE OF%'",
    )
    .bind(format!("*{STAMPING_TRIGGER_INFIX}*"))
    .fetch_all(pool)
    .await
    .context("listing the column-filtered stamping triggers")?;
    let mut stamped: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (table, sql) in filtered {
        let sql = sql.split_whitespace().collect::<Vec<_>>().join(" ");
        let columns = sql
            .split_once("UPDATE OF")
            .and_then(|(_, rest)| rest.split_once(" ON "))
            .map_or("", |(columns, _)| columns);
        stamped
            .entry(table)
            .or_default()
            .extend(columns.split(',').map(|column| column.trim().to_owned()));
    }
    Ok(stamped)
}
