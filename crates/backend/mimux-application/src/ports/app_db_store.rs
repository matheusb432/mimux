/// App-level persisted-state capability used by checked `SQLx` operations.
pub trait AppDbStore: Clone + Send + Sync + 'static {
    fn pool(&self) -> &sqlx::SqlitePool;

    fn begin_write(
        &self,
    ) -> impl Future<Output = Result<sqlx::Transaction<'static, sqlx::Sqlite>, sqlx::Error>> + Send
    {
        self.pool().begin_with("BEGIN IMMEDIATE")
    }
}
