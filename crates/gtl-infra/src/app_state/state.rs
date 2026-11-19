use std::{
    future::Future,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use anyhow::Context as _;
use gtl_application::ports::{ProjectCatalogueAccessError, SharedProjectCatalogue};
use gtl_models::projects::catalogue::Project;
use parking_lot::Mutex;
use sqlx::{
    Sqlite, SqlitePool,
    pool::PoolConnection,
    sqlite::{SqliteConnectOptions, SqlitePoolOptions},
};

const DATABASE_WAIT_MAX: Duration = Duration::from_secs(5);

type CatalogueWriteListener = Box<dyn FnMut() + Send>;

/// Shares one connection to the application database between every clone, beside the project
/// catalogue the module's settings belong to.
///
/// One connection serializes the module's statements, and a connection is released only after
/// its transaction ends.
#[derive(Clone)]
pub struct SqliteAppState {
    inner: Arc<SqliteAppStateInner>,
}

struct SqliteAppStateInner {
    pool: SqlitePool,
    database_path: PathBuf,
    runtime: tokio::runtime::Handle,
    catalogue_write_listener: Arc<Mutex<Option<CatalogueWriteListener>>>,
    project_catalogue: SharedProjectCatalogue,
}

impl std::fmt::Debug for SqliteAppState {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SqliteAppState")
            .field("database_path", &self.inner.database_path)
            .finish_non_exhaustive()
    }
}

impl SqliteAppState {
    /// Opens the application database at `database_path`, whose git catalog is applied, for the
    /// projects `project_catalogue` lists.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # async fn open() -> anyhow::Result<()> {
    /// # let catalogue: gtl_application::ports::SharedProjectCatalogue = unimplemented!();
    /// let state = gtl_infra::app_state::SqliteAppState::open(
    ///     std::path::Path::new("/var/lib/mimux/mimux.db"),
    ///     catalogue,
    /// )
    /// .await?;
    /// let state_clone = state.clone();
    /// # drop(state_clone);
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Returns an error when the database is missing, lacks the git catalog, or refuses the
    /// connection's pragmas.
    pub async fn open(
        database_path: &Path,
        project_catalogue: SharedProjectCatalogue,
    ) -> anyhow::Result<Self> {
        Self::open_with_wait_max(database_path, project_catalogue, DATABASE_WAIT_MAX).await
    }

    async fn open_with_wait_max(
        database_path: &Path,
        project_catalogue: SharedProjectCatalogue,
        connection_wait_max: Duration,
    ) -> anyhow::Result<Self> {
        let catalogue_write_listener = Arc::default();
        let pool = connect(
            database_path,
            connection_wait_max,
            &catalogue_write_listener,
        )
        .await
        .with_context(|| {
            format!(
                "failed to open the git module's app state in {}",
                database_path.display()
            )
        })?;
        Ok(Self {
            inner: Arc::new(SqliteAppStateInner {
                pool,
                database_path: database_path.to_path_buf(),
                runtime: tokio::runtime::Handle::current(),
                catalogue_write_listener,
                project_catalogue,
            }),
        })
    }

    /// Opens `mimux.db` in `directory`, creating it with the git catalog when it is absent, for
    /// an empty catalogue held in memory.
    #[cfg(any(test, feature = "testing"))]
    pub async fn open_for_test(directory: &Path) -> anyhow::Result<Self> {
        Self::open_for_test_with_catalogue(
            directory,
            Arc::new(gtl_application::ports::InMemoryProjectCatalogue::default()),
        )
        .await
    }

    /// Opens `mimux.db` in `directory`, creating it with the git catalog when it is absent, for
    /// the projects `project_catalogue` lists.
    #[cfg(any(test, feature = "testing"))]
    pub async fn open_for_test_with_catalogue(
        directory: &Path,
        project_catalogue: SharedProjectCatalogue,
    ) -> anyhow::Result<Self> {
        std::fs::create_dir_all(directory)?;
        let database_path = directory.join("mimux.db");
        if !database_path.exists() {
            crate::testing::apply_git_catalog(&database_path).await;
        }
        Self::open(&database_path, project_catalogue).await
    }

    /// The project catalogue the module's settings belong to.
    #[must_use]
    pub fn project_catalogue(&self) -> &SharedProjectCatalogue {
        &self.inner.project_catalogue
    }

    /// Every project in the catalogue.
    ///
    /// # Errors
    ///
    /// Returns an error when the catalogue cannot answer.
    pub async fn catalogue_projects(&self) -> Result<Vec<Project>, ProjectCatalogueAccessError> {
        self.inner.project_catalogue.list_catalogue_projects().await
    }

    /// Waits for the module's connection, which one caller holds at a time.
    ///
    /// # Errors
    ///
    /// Returns an error naming the database when the connection stays busy past the wait limit.
    pub async fn connection(&self) -> anyhow::Result<PoolConnection<Sqlite>> {
        self.inner.pool.acquire().await.with_context(|| {
            format!(
                "waiting for the git module's database connection to {}",
                self.inner.database_path.display()
            )
        })
    }

    /// Runs `future` to completion on a thread that may block, such as a `spawn_blocking` task,
    /// a thread of its own, or a worker of a multi-thread runtime.
    ///
    /// # Panics
    ///
    /// Panics on the thread that drives a current-thread runtime, which cannot lend itself to
    /// blocking work.
    pub fn block_on<F: Future>(&self, future: F) -> F::Output {
        let flavor = tokio::runtime::Handle::try_current().map(|runtime| runtime.runtime_flavor());
        if matches!(flavor, Ok(tokio::runtime::RuntimeFlavor::MultiThread)) {
            tokio::task::block_in_place(|| self.inner.runtime.block_on(future))
        } else {
            self.inner.runtime.block_on(future)
        }
    }

    /// Calls `written` for each project settings row this state's connection writes, replacing
    /// any earlier listener.
    ///
    /// It runs inside the writer's statement, so it must not block or touch this state. A reader
    /// that then takes [`Self::connection`] waits for the writer's commit. Writes by other
    /// connections are not reported.
    pub fn on_project_catalogue_write(&self, written: impl FnMut() + Send + 'static) {
        *self.inner.catalogue_write_listener.lock() = Some(Box::new(written));
    }
}

async fn connect(
    database_path: &Path,
    connection_wait_max: Duration,
    catalogue_write_listener: &Arc<Mutex<Option<CatalogueWriteListener>>>,
) -> anyhow::Result<SqlitePool> {
    let options = SqliteConnectOptions::new()
        .filename(database_path)
        .busy_timeout(DATABASE_WAIT_MAX)
        .foreign_keys(true);
    let listener = Arc::clone(catalogue_write_listener);
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .acquire_timeout(connection_wait_max)
        .idle_timeout(None)
        .max_lifetime(None)
        .after_connect(move |connection, _| {
            let listener = Arc::clone(&listener);
            Box::pin(async move {
                connection
                    .lock_handle()
                    .await?
                    .set_update_hook(move |change| report_catalogue_write(&listener, change.table));
                Ok(())
            })
        })
        .connect_with(options)
        .await?;
    let catalog_applied = sqlx::query_scalar!(
        r#"SELECT EXISTS(
            SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = 'git_project_settings'
        ) AS "applied!: bool""#
    )
    .fetch_one(&pool)
    .await
    .context("checking for the git catalog")?;
    anyhow::ensure!(
        catalog_applied,
        "the database lacks the git catalog; the application migrator applies it"
    );
    Ok(pool)
}

fn report_catalogue_write(listener: &Mutex<Option<CatalogueWriteListener>>, table: &str) {
    if table == "git_project_settings"
        && let Some(written) = listener.lock().as_mut()
    {
        written();
    }
}

#[cfg(test)]
mod tests {
    use std::{
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
        time::Duration,
    };

    use gtl_application::ports::SharedProjectCatalogue;

    use super::SqliteAppState;

    #[tokio::test]
    async fn opening_requires_an_existing_database_with_the_git_catalog() {
        let directory = tempfile::tempdir().unwrap();
        let database_path = directory.path().join("mimux.db");

        let catalogue: SharedProjectCatalogue =
            Arc::new(gtl_application::ports::InMemoryProjectCatalogue::default());
        assert!(
            SqliteAppState::open(&database_path, catalogue.clone())
                .await
                .is_err()
        );
        assert!(!database_path.exists());

        let mut connection = <sqlx::SqliteConnection as sqlx::Connection>::connect_with(
            &sqlx::sqlite::SqliteConnectOptions::new()
                .filename(&database_path)
                .create_if_missing(true),
        )
        .await
        .unwrap();
        sqlx::raw_sql("CREATE TABLE unrelated (id INTEGER PRIMARY KEY);")
            .execute(&mut connection)
            .await
            .unwrap();
        drop(connection);
        let error = SqliteAppState::open(&database_path, catalogue.clone())
            .await
            .unwrap_err();
        assert!(format!("{error:#}").contains("git catalog"), "{error:#}");

        crate::testing::apply_git_catalog(&database_path).await;
        SqliteAppState::open(&database_path, catalogue)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn clone_shares_the_connection_of_the_original() {
        let directory = tempfile::tempdir().unwrap();
        let state = SqliteAppState::open_for_test(directory.path())
            .await
            .unwrap();
        let state_clone = state.clone();
        sqlx::raw_sql(
            "CREATE TEMP TABLE connection_local (value TEXT NOT NULL); \
             INSERT INTO connection_local (value) VALUES ('shared');",
        )
        .execute(&mut *state.connection().await.unwrap())
        .await
        .unwrap();

        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM connection_local")
            .fetch_one(&mut *state_clone.connection().await.unwrap())
            .await
            .unwrap();

        assert_eq!(count, 1);
    }

    #[tokio::test]
    async fn open_error_identifies_the_database() {
        let directory = tempfile::tempdir().unwrap();
        let database_path = directory.path().join("not-a-database");
        std::fs::write(&database_path, "this file is not SQLite").unwrap();

        let error = SqliteAppState::open(
            &database_path,
            Arc::new(gtl_application::ports::InMemoryProjectCatalogue::default()),
        )
        .await
        .unwrap_err();

        assert_eq!(
            error.to_string(),
            format!(
                "failed to open the git module's app state in {}",
                database_path.display()
            )
        );
        assert!(
            error.chain().nth(1).is_some(),
            "initialization error must retain its source"
        );
    }

    #[tokio::test]
    async fn connection_wait_is_bounded_and_names_the_database() {
        let directory = tempfile::tempdir().unwrap();
        SqliteAppState::open_for_test(directory.path())
            .await
            .unwrap();
        let state = SqliteAppState::open_with_wait_max(
            &directory.path().join("mimux.db"),
            Arc::new(gtl_application::ports::InMemoryProjectCatalogue::default()),
            Duration::from_millis(10),
        )
        .await
        .unwrap();
        let _held = state.connection().await.unwrap();

        let error = state.connection().await.unwrap_err();

        assert!(
            error
                .to_string()
                .contains(&directory.path().display().to_string())
        );
    }

    #[tokio::test]
    async fn catalogue_writes_reach_the_listener() {
        let directory = tempfile::tempdir().unwrap();
        let state = SqliteAppState::open_for_test(directory.path())
            .await
            .unwrap();
        let writes = Arc::new(AtomicUsize::new(0));
        let writes_listener = Arc::clone(&writes);
        state.on_project_catalogue_write(move || {
            writes_listener.fetch_add(1, Ordering::Relaxed);
        });

        sqlx::query("INSERT INTO git_project_settings (project_id) VALUES ('FIX')")
            .execute(&mut *state.connection().await.unwrap())
            .await
            .unwrap();

        assert_eq!(writes.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn app_state_is_clone_send_sync_static() {
        fn assert_bounds<T: Clone + Send + Sync + 'static>() {}

        assert_bounds::<SqliteAppState>();
    }
}
