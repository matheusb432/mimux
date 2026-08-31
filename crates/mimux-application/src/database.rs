use sqlx::{Connection as _, Sqlite, SqliteConnection, Transaction};

pub(crate) async fn begin_write(
    connection: &mut SqliteConnection,
) -> Result<Transaction<'_, Sqlite>, sqlx::Error> {
    connection.begin_with("BEGIN IMMEDIATE").await
}
