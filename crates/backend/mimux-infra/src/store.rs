/// A cloneable application database store backed by a `SQLx` `SQLite` pool.
#[derive(Debug, Clone)]
pub struct SqliteStore(sqlx::SqlitePool);

impl SqliteStore {
    pub fn new(pool: sqlx::SqlitePool) -> Self {
        Self(pool)
    }
}

impl mimux_application::ports::AppDbStore for SqliteStore {
    fn pool(&self) -> &sqlx::SqlitePool {
        &self.0
    }
}
