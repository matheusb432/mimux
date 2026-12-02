//! A project catalogue for tests, kept in the test database beside the module's tables so every
//! store over one database, and a test server across restarts, sees one list. mimux-server
//! implements the real catalogue over core's projects.

use std::{path::PathBuf, sync::Arc};

use anyhow::Context as _;
use pwf_application::ports::project_catalogue::{
    CatalogueConflict, CatalogueFuture, CatalogueProject, CatalogueProjectDirectory,
    CatalogueProjectRegistration, ProjectCatalogue, ProjectCatalogueError,
};
use pwf_models::project::{ProjectCreatedAt, ProjectId, ProjectName, ProjectStatus};
use pwf_wire::project::ProjectScopeDefault;
use sqlx::SqlitePool;
use tokio::sync::watch;

const CREATE_TABLES: &str = "\
    CREATE TABLE IF NOT EXISTS test_catalogue_project ( \
        project_id  TEXT PRIMARY KEY, \
        title       TEXT NOT NULL COLLATE NOCASE UNIQUE, \
        directory   TEXT NOT NULL UNIQUE, \
        status      TEXT NOT NULL DEFAULT 'active', \
        created_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')) \
    ); \
    CREATE TABLE IF NOT EXISTS test_catalogue_scope ( \
        position      INTEGER PRIMARY KEY, \
        profile_name  TEXT NOT NULL, \
        project_id    TEXT NOT NULL \
    );";

/// The catalogue the tasks module's own tests and test server use.
#[derive(Clone)]
pub struct FakeProjectCatalogue {
    pool: SqlitePool,
    changes: Arc<watch::Sender<u64>>,
}

impl FakeProjectCatalogue {
    #[must_use]
    pub fn new(pool: SqlitePool) -> Self {
        Self {
            pool,
            changes: Arc::new(watch::channel(0).0),
        }
    }

    /// Adds a catalogue project directly, as a fixture does for a project core already knows.
    ///
    /// # Errors
    ///
    /// Fails when the database refuses the row.
    pub async fn insert(
        pool: &SqlitePool,
        id: &str,
        title: &str,
        directory: &str,
        status: ProjectStatus,
    ) -> anyhow::Result<()> {
        create_tables(pool).await?;
        sqlx::query(
            "INSERT INTO test_catalogue_project (project_id, title, directory, status, created_at) \
             VALUES (?1, ?2, ?3, ?4, '2026-07-26T00:00:00.000Z')",
        )
        .bind(id)
        .bind(title)
        .bind(directory)
        .bind(status.name())
        .execute(pool)
        .await
        .context("inserting a test catalogue project")?;
        Ok(())
    }

    /// Adds a project pwf tracks, as a fixture does: a catalogue project, whose directory is the
    /// task directory when that is absolute, and its settings row.
    ///
    /// # Errors
    ///
    /// Fails when the database refuses a row.
    pub async fn insert_tracked(
        pool: &SqlitePool,
        id: &str,
        title: &str,
        tasks_path: &str,
        status: ProjectStatus,
    ) -> anyhow::Result<()> {
        let directory = if tasks_path.starts_with('/') {
            tasks_path.to_owned()
        } else {
            format!("/catalogue/{id}")
        };
        Self::insert(pool, id, title, &directory, status).await?;
        sqlx::query(
            "INSERT INTO tasks_project_settings (project_id, tasks_kind, tasks_path) \
             VALUES (?1, 'directory', ?2)",
        )
        .bind(id)
        .bind(tasks_path)
        .execute(pool)
        .await
        .context("inserting test project settings")?;
        Ok(())
    }

    /// Makes `projects` the active profile's, or leaves no profile active for `None`.
    ///
    /// # Errors
    ///
    /// Fails when the database refuses the rows.
    pub async fn scope_default_set(
        pool: &SqlitePool,
        scope: Option<(&str, &[&str])>,
    ) -> anyhow::Result<()> {
        create_tables(pool).await?;
        sqlx::query("DELETE FROM test_catalogue_scope")
            .execute(pool)
            .await?;
        if let Some((profile, projects)) = scope {
            for (position, project) in projects.iter().enumerate() {
                sqlx::query(
                    "INSERT INTO test_catalogue_scope (position, profile_name, project_id) \
                     VALUES (?1, ?2, ?3)",
                )
                .bind(i64::try_from(position)?)
                .bind(profile)
                .bind(project)
                .execute(pool)
                .await?;
            }
            if projects.is_empty() {
                sqlx::query(
                    "INSERT INTO test_catalogue_scope (position, profile_name, project_id) \
                     VALUES (-1, ?1, '')",
                )
                .bind(profile)
                .execute(pool)
                .await?;
            }
        }
        Ok(())
    }

    fn changed(&self) {
        self.changes
            .send_modify(|generation| *generation = generation.wrapping_add(1));
    }

    async fn read(
        &self,
        id: &ProjectId,
    ) -> Result<Option<CatalogueProject>, ProjectCatalogueError> {
        create_tables(&self.pool).await.map_err(unexpected)?;
        let row: Option<Row> = sqlx::query_as(
            "SELECT project_id, title, directory, status, created_at \
             FROM test_catalogue_project WHERE project_id = ?1",
        )
        .bind(id.as_ref())
        .fetch_optional(&self.pool)
        .await
        .map_err(|error| unexpected(error.into()))?;
        row.map(project_from_row).transpose().map_err(unexpected)
    }

    async fn update(
        &self,
        id: &ProjectId,
        change: Change,
    ) -> Result<CatalogueProject, ProjectCatalogueError> {
        create_tables(&self.pool).await.map_err(unexpected)?;
        let query = match change {
            Change::Status(status) => {
                sqlx::query("UPDATE test_catalogue_project SET status = ?1 WHERE project_id = ?2")
                    .bind(status.name())
            }
            Change::Title(title) => {
                sqlx::query("UPDATE test_catalogue_project SET title = ?1 WHERE project_id = ?2")
                    .bind(title)
            }
            Change::Directory(directory) => sqlx::query(
                "UPDATE test_catalogue_project SET directory = ?1 WHERE project_id = ?2",
            )
            .bind(directory),
        };
        let result = query.bind(id.as_ref()).execute(&self.pool).await;
        match result {
            Ok(done) if done.rows_affected() == 0 => {
                return Err(ProjectCatalogueError::ProjectNotFound { id: id.clone() });
            }
            Ok(_) => {}
            Err(error) => return Err(write_error(error)),
        }
        self.changed();
        self.read(id)
            .await?
            .ok_or_else(|| ProjectCatalogueError::ProjectNotFound { id: id.clone() })
    }
}

enum Change {
    Status(ProjectStatus),
    Title(String),
    Directory(String),
}

type Row = (String, String, String, String, String);

async fn create_tables(pool: &SqlitePool) -> anyhow::Result<()> {
    sqlx::raw_sql(CREATE_TABLES)
        .execute(pool)
        .await
        .context("creating the test catalogue")?;
    Ok(())
}

fn project_from_row(row: Row) -> anyhow::Result<CatalogueProject> {
    let (id, title, directory, status, created_at) = row;
    Ok(CatalogueProject {
        id: ProjectId::try_new(id)?,
        title: ProjectName::try_new(title)?,
        directory: CatalogueProjectDirectory::try_new(PathBuf::from(directory))?,
        status: match status.as_str() {
            "active" => ProjectStatus::Active,
            "paused" => ProjectStatus::Paused,
            "unmanaged" => ProjectStatus::Unmanaged,
            other => anyhow::bail!("test catalogue status {other:?} is unknown"),
        },
        created_at: ProjectCreatedAt::try_new(created_at)?,
    })
}

fn unexpected(error: anyhow::Error) -> ProjectCatalogueError {
    ProjectCatalogueError::Unexpected(error)
}

fn write_error(error: sqlx::Error) -> ProjectCatalogueError {
    let message = error
        .as_database_error()
        .filter(|database| database.is_unique_violation())
        .map(|database| database.message().to_owned());
    match message {
        Some(message) if message.contains("directory") => ProjectCatalogueError::Conflict {
            field: CatalogueConflict::Directory,
        },
        Some(message) if message.contains("title") => ProjectCatalogueError::Conflict {
            field: CatalogueConflict::Title,
        },
        Some(_) => ProjectCatalogueError::Conflict {
            field: CatalogueConflict::Id,
        },
        None => unexpected(error.into()),
    }
}

impl ProjectCatalogue for FakeProjectCatalogue {
    fn projects_list(
        &self,
    ) -> CatalogueFuture<'_, Result<Vec<CatalogueProject>, ProjectCatalogueError>> {
        Box::pin(async move {
            create_tables(&self.pool).await.map_err(unexpected)?;
            let rows: Vec<Row> = sqlx::query_as(
                "SELECT project_id, title, directory, status, created_at \
                 FROM test_catalogue_project ORDER BY project_id",
            )
            .fetch_all(&self.pool)
            .await
            .map_err(|error| unexpected(error.into()))?;
            rows.into_iter()
                .map(project_from_row)
                .collect::<anyhow::Result<_>>()
                .map_err(unexpected)
        })
    }

    fn project_get<'a>(
        &'a self,
        id: &'a ProjectId,
    ) -> CatalogueFuture<'a, Result<Option<CatalogueProject>, ProjectCatalogueError>> {
        Box::pin(self.read(id))
    }

    fn project_register(
        &self,
        registration: CatalogueProjectRegistration,
    ) -> CatalogueFuture<'_, Result<CatalogueProject, ProjectCatalogueError>> {
        Box::pin(async move {
            create_tables(&self.pool).await.map_err(unexpected)?;
            sqlx::query(
                "INSERT INTO test_catalogue_project (project_id, title, directory) \
                 VALUES (?1, ?2, ?3)",
            )
            .bind(registration.id.as_ref())
            .bind(registration.title.as_ref())
            .bind(
                registration
                    .directory
                    .as_path()
                    .to_string_lossy()
                    .into_owned(),
            )
            .execute(&self.pool)
            .await
            .map_err(write_error)?;
            self.changed();
            self.read(&registration.id).await?.ok_or_else(|| {
                ProjectCatalogueError::ProjectNotFound {
                    id: registration.id.clone(),
                }
            })
        })
    }

    fn project_pause<'a>(
        &'a self,
        id: &'a ProjectId,
    ) -> CatalogueFuture<'a, Result<CatalogueProject, ProjectCatalogueError>> {
        Box::pin(self.update(id, Change::Status(ProjectStatus::Paused)))
    }

    fn project_resume<'a>(
        &'a self,
        id: &'a ProjectId,
    ) -> CatalogueFuture<'a, Result<CatalogueProject, ProjectCatalogueError>> {
        Box::pin(self.update(id, Change::Status(ProjectStatus::Active)))
    }

    fn project_remove<'a>(
        &'a self,
        id: &'a ProjectId,
    ) -> CatalogueFuture<'a, Result<(), ProjectCatalogueError>> {
        Box::pin(async move {
            create_tables(&self.pool).await.map_err(unexpected)?;
            let mut transaction = self
                .pool
                .begin()
                .await
                .map_err(|error| unexpected(error.into()))?;
            let catalogue_held =
                sqlx::query("DELETE FROM test_catalogue_project WHERE project_id = ?1")
                    .bind(id.as_ref())
                    .execute(&mut *transaction)
                    .await
                    .map_err(|error| unexpected(error.into()))?
                    .rows_affected()
                    != 0;
            let settings_held = crate::project_store::delete_project_settings(id, &mut transaction)
                .await
                .map_err(|error| unexpected(error.into()))?;
            if !catalogue_held && !settings_held {
                return Err(ProjectCatalogueError::ProjectNotFound { id: id.clone() });
            }
            transaction
                .commit()
                .await
                .map_err(|error| unexpected(error.into()))?;
            self.changed();
            Ok(())
        })
    }

    fn project_title_set<'a>(
        &'a self,
        id: &'a ProjectId,
        title: ProjectName,
    ) -> CatalogueFuture<'a, Result<CatalogueProject, ProjectCatalogueError>> {
        Box::pin(self.update(id, Change::Title(title.into_inner())))
    }

    fn project_directory_set<'a>(
        &'a self,
        id: &'a ProjectId,
        directory: CatalogueProjectDirectory,
    ) -> CatalogueFuture<'a, Result<CatalogueProject, ProjectCatalogueError>> {
        Box::pin(self.update(
            id,
            Change::Directory(directory.as_path().to_string_lossy().into_owned()),
        ))
    }

    fn scope_default_get(
        &self,
    ) -> CatalogueFuture<'_, Result<Option<ProjectScopeDefault>, ProjectCatalogueError>> {
        Box::pin(async move {
            create_tables(&self.pool).await.map_err(unexpected)?;
            let rows: Vec<(String, String)> = sqlx::query_as(
                "SELECT profile_name, project_id FROM test_catalogue_scope ORDER BY position",
            )
            .fetch_all(&self.pool)
            .await
            .map_err(|error| unexpected(error.into()))?;
            let Some((profile_name, _)) = rows.first() else {
                return Ok(None);
            };
            let profile_name = profile_name.clone();
            let projects = rows
                .into_iter()
                .filter(|(_, project)| !project.is_empty())
                .map(|(_, project)| ProjectId::try_new(project))
                .collect::<Result<_, _>>()
                .map_err(|error| unexpected(error.into()))?;
            Ok(Some(ProjectScopeDefault {
                profile_name,
                projects,
            }))
        })
    }

    fn changes_subscribe(&self) -> watch::Receiver<u64> {
        self.changes.subscribe()
    }
}
