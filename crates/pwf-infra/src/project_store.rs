//! pwf's projects: the catalogue's projects, which mimux's core owns, that have a row of the tasks
//! module's settings. Titles, source directories, pause, and creation times are the catalogue's;
//! task locations, Obsidian vaults, snapshots, landings, and task-number counters are the
//! module's.

use std::{collections::BTreeSet, sync::Arc};

use pwf_application::{
    ports::{
        project_catalogue::{CatalogueProject, CatalogueProjectDirectory, ProjectCatalogue},
        project_store::{ProjectStore, TaskSequenceError},
    },
    project::{
        add_project::AddProjectError, get_project::GetProjectError,
        list_projects::ListProjectsError, pause_project::PauseProjectError,
        remove_project::RemoveProjectError, rename_project::RenameProjectError,
        resume_project::ResumeProjectError, runtime_path, update_project::UpdateProjectError,
    },
};
use pwf_models::{
    project::{
        HomeDirectory, ObsidianVault, Project, ProjectId, ProjectLanding, ProjectLandingCommand,
        ProjectSource, ProjectSourceKind, ProjectSourceValue, ProjectTasks, ProjectTasksKind,
        ProjectTasksPath,
    },
    task::TaskId,
};
use pwf_wire::project::{
    GetProject, ProjectFields, ProjectStateChange, ProjectStatusFilter, RenameProject,
    UpdateProject,
};
use tokio::sync::{Mutex, watch};

mod add_project;
mod cache;
mod remove_project;
mod rename_project;
mod settings_rows;
mod state_change;
mod task_sequence;
mod update_project;

use settings_rows::SettingsRow;

#[derive(Clone)]
pub struct SqliteProjectStore {
    pool: sqlx::SqlitePool,
    catalogue: Arc<dyn ProjectCatalogue>,
    home: HomeDirectory,
    state: Arc<Mutex<State>>,
    registry_changed: Option<Arc<tokio::sync::Notify>>,
}

struct State {
    connection: Option<sqlx::SqliteConnection>,
    cache: cache::ProjectCache,
    catalogue_changes: watch::Receiver<u64>,
    #[cfg(test)]
    reads: usize,
}

impl State {
    async fn connection(
        &mut self,
        pool: &sqlx::SqlitePool,
    ) -> Result<&mut sqlx::SqliteConnection, sqlx::Error> {
        match self.connection {
            Some(ref mut connection) => Ok(connection),
            None => Ok(self.connection.insert(pool.acquire().await?.detach())),
        }
    }

    /// Forgets the cached projects once the catalogue changed under them.
    fn follow_catalogue(&mut self) {
        if self.catalogue_changes.has_changed().unwrap_or(false) {
            self.catalogue_changes.mark_unchanged();
            self.cache.clear();
        }
    }
}

impl SqliteProjectStore {
    /// A store over the module's settings in `pool` and the projects of `catalogue`, resolving
    /// `~/` paths against `home`.
    #[must_use]
    pub fn new(
        pool: sqlx::SqlitePool,
        catalogue: Arc<dyn ProjectCatalogue>,
        home: HomeDirectory,
    ) -> Self {
        let catalogue_changes = catalogue.changes_subscribe();
        Self {
            pool,
            catalogue,
            home,
            state: Arc::new(Mutex::new(State {
                connection: None,
                cache: cache::ProjectCache::default(),
                catalogue_changes,
                #[cfg(test)]
                reads: 0,
            })),
            registry_changed: None,
        }
    }

    /// A store over the test catalogue kept in `pool`, for tests.
    #[cfg(any(test, feature = "testing"))]
    #[must_use]
    pub fn with_test_catalogue(pool: sqlx::SqlitePool, home: HomeDirectory) -> Self {
        let catalogue = crate::project_catalogue_fake::FakeProjectCatalogue::new(pool.clone());
        Self::new(pool, Arc::new(catalogue), home)
    }

    /// Wakes `registry_changed` after each completed registry write, so that the replica layer
    /// serves it to peers promptly.
    #[must_use]
    pub fn with_change_notifier(mut self, registry_changed: Arc<tokio::sync::Notify>) -> Self {
        self.registry_changed = Some(registry_changed);
        self
    }

    /// The catalogue the store reads projects from.
    #[must_use]
    pub fn catalogue(&self) -> &Arc<dyn ProjectCatalogue> {
        &self.catalogue
    }

    fn notify_changed(&self) {
        if let Some(registry_changed) = &self.registry_changed {
            registry_changed.notify_one();
        }
    }

    /// Forgets the cached projects once another writer, such as the replica layer applying a
    /// peer's records, committed registry changes.
    pub async fn forget_cached_projects(&self) {
        self.state.lock().await.cache.clear();
    }

    /// Composes the settings rows with their catalogue projects; a row whose project the
    /// catalogue lacks is not one of pwf's projects yet.
    fn compose_all(
        &self,
        rows: Vec<SettingsRow>,
        catalogue: Vec<CatalogueProject>,
    ) -> Result<Vec<Project>, ProjectRowError> {
        let mut catalogue: std::collections::BTreeMap<ProjectId, CatalogueProject> = catalogue
            .into_iter()
            .map(|project| (project.id.clone(), project))
            .collect();
        rows.into_iter()
            .filter_map(|row| {
                let id = ProjectId::try_new(row.project_id.clone()).ok()?;
                let project = catalogue.remove(&id)?;
                Some(compose(row, &project, &self.home))
            })
            .collect()
    }

    async fn compose_one(
        &self,
        id: &ProjectId,
        connection: &mut sqlx::SqliteConnection,
    ) -> Result<Option<Project>, ComposeError> {
        let Some(row) = settings_rows::get(id, connection)
            .await
            .map_err(|error| ComposeError::new("reading project settings", error.into()))?
        else {
            return Ok(None);
        };
        let Some(catalogue) =
            self.catalogue.project_get(id).await.map_err(|error| {
                ComposeError::new("reading the project catalogue", error.into())
            })?
        else {
            return Ok(None);
        };
        compose(row, &catalogue, &self.home)
            .map(Some)
            .map_err(|error| ComposeError::new("converting project", error.into()))
    }
}

/// The source a catalogue project's directory gives a pwf project: none when it is the task
/// directory, which core takes for a project registered without a source.
fn source_from_directory(
    directory: &CatalogueProjectDirectory,
    tasks: &ProjectTasksPath,
    home: &HomeDirectory,
) -> Result<Option<ProjectSource>, ProjectRowError> {
    let is_task_directory = runtime_path::resolve(tasks.as_ref(), home)
        .is_ok_and(|resolved| resolved.path() == directory.as_path());
    if is_task_directory {
        return Ok(None);
    }
    let shown =
        crate::record_kinds::home_relative_path(&directory.as_path().to_string_lossy(), home);
    Ok(Some(ProjectSource::new(
        ProjectSourceKind::Directory,
        project_value("source", shown, ProjectSourceValue::try_new)?,
    )))
}

/// The directory core keeps for a project: its source, or else its task directory.
fn catalogue_directory(
    source: Option<&ProjectSource>,
    tasks: &ProjectTasksPath,
    home: &HomeDirectory,
) -> anyhow::Result<CatalogueProjectDirectory> {
    let raw = source.map_or_else(|| tasks.as_ref(), |source| source.value().as_ref());
    let resolved = runtime_path::resolve(raw, home)?;
    Ok(CatalogueProjectDirectory::try_new(
        resolved.path().to_path_buf(),
    )?)
}

fn compose(
    row: SettingsRow,
    catalogue: &CatalogueProject,
    home: &HomeDirectory,
) -> Result<Project, ProjectRowError> {
    let id = project_value("id", row.project_id, ProjectId::try_new)?;
    let tasks_kind = project_value("tasks kind", row.tasks_kind, |value| {
        ProjectTasksKind::try_from(value.as_str())
    })?;
    let tasks_path = project_value("tasks path", row.tasks_path, ProjectTasksPath::try_new)?;
    let source = source_from_directory(&catalogue.directory, &tasks_path, home)?;
    let landing = project_landing(&row.landing_mode, row.landing_command)?;
    Ok(Project {
        id,
        title: catalogue.title.clone(),
        source,
        tasks: ProjectTasks::new(tasks_kind, tasks_path),
        obsidian_vault: row
            .obsidian_vault
            .map(|value| project_value("obsidian_vault", value, ObsidianVault::try_new))
            .transpose()?,
        created_at: catalogue.created_at.clone(),
        status: catalogue.status,
        snapshot_enabled: row.snapshot_enabled,
        landing,
    })
}

#[derive(Debug, thiserror::Error)]
#[error("persisted project {field} value {value:?} is invalid: {source}")]
pub(super) struct ProjectRowError {
    pub(super) field: &'static str,
    pub(super) value: String,
    #[source]
    pub(super) source: anyhow::Error,
}

struct ComposeError {
    context: &'static str,
    source: anyhow::Error,
}

impl ComposeError {
    const fn new(context: &'static str, source: anyhow::Error) -> Self {
        Self { context, source }
    }
}

const LANDING_MODE_OFF: &str = "off";
const LANDING_MODE_BUILTIN: &str = "builtin";
const LANDING_MODE_COMMAND: &str = "command";

fn project_landing(mode: &str, command: Option<String>) -> Result<ProjectLanding, ProjectRowError> {
    match (mode, command) {
        (LANDING_MODE_OFF, None) => Ok(ProjectLanding::Off),
        (LANDING_MODE_BUILTIN, None) => Ok(ProjectLanding::Builtin),
        (LANDING_MODE_COMMAND, Some(command)) => Ok(ProjectLanding::Command(project_value(
            "landing_command",
            command,
            ProjectLandingCommand::try_new,
        )?)),
        (_, command) => Err(ProjectRowError {
            field: "landing",
            value: format!("{mode:?}: {command:?}"),
            source: anyhow::anyhow!("landing mode must be off, builtin, or command with a command"),
        }),
    }
}

/// The `landing_mode` and `landing_command` columns that store a landing.
fn landing_columns(landing: &ProjectLanding) -> (&'static str, Option<&str>) {
    match landing {
        ProjectLanding::Off => (LANDING_MODE_OFF, None),
        ProjectLanding::Builtin => (LANDING_MODE_BUILTIN, None),
        ProjectLanding::Command(command) => (LANDING_MODE_COMMAND, Some(command.as_ref())),
    }
}

fn project_value<T, E>(
    field: &'static str,
    value: String,
    conversion: impl FnOnce(String) -> Result<T, E>,
) -> Result<T, ProjectRowError>
where
    E: std::error::Error + Send + Sync + 'static,
{
    conversion(value.clone()).map_err(|source| ProjectRowError {
        field,
        value,
        source: anyhow::Error::new(source),
    })
}

struct ProjectTaskLocationsError {
    context: &'static str,
    source: anyhow::Error,
}

async fn other_task_locations(
    connection: &mut sqlx::SqliteConnection,
    excluded_id: &ProjectId,
) -> Result<Vec<(ProjectId, ProjectTasksPath)>, ProjectTaskLocationsError> {
    let unexpected = |context, source| ProjectTaskLocationsError { context, source };
    settings_rows::other_task_locations(excluded_id, connection)
        .await
        .map_err(|error| unexpected("reading project task locations", error.into()))?
        .into_iter()
        .map(|(id, tasks_path)| {
            let id = ProjectId::try_new(id)
                .map_err(|error| unexpected("converting project task location id", error.into()))?;
            let tasks_path = ProjectTasksPath::try_new(tasks_path).map_err(|error| {
                unexpected("converting project task location path", error.into())
            })?;
            Ok((id, tasks_path))
        })
        .collect()
}

/// Drops pwf's settings for a project, and its groups, group members, and fold choices with them,
/// within the caller's write. Reports whether pwf held settings.
///
/// # Errors
///
/// Fails when the database refuses the deletion.
pub async fn delete_project_settings(
    id: &ProjectId,
    connection: &mut sqlx::SqliteConnection,
) -> Result<bool, sqlx::Error> {
    settings_rows::delete(id, connection).await
}

/// The project when the query's status filter admits it.
fn eligible(query: GetProject, project: Project) -> Result<Project, GetProjectError> {
    if query.status.includes_paused() || project.status.is_active() {
        Ok(project)
    } else {
        Err(GetProjectError::ProjectNotFound { id: query.id })
    }
}

impl ProjectStore for SqliteProjectStore {
    async fn reserve_task_id(
        &self,
        project: &ProjectId,
        floor: Option<&TaskId>,
    ) -> Result<Option<TaskId>, TaskSequenceError> {
        let mut state = self.state.lock().await;
        let connection = state
            .connection(&self.pool)
            .await
            .map_err(|source| TaskSequenceError::Unexpected(source.into()))?;
        let reserved = task_sequence::reserve(project, floor, connection).await;
        if matches!(reserved, Ok(Some(_))) {
            self.notify_changed();
        }
        reserved
    }

    async fn advance_task_sequence(
        &self,
        project: &ProjectId,
        highest: Option<&TaskId>,
    ) -> Result<(), TaskSequenceError> {
        let mut state = self.state.lock().await;
        let connection = state
            .connection(&self.pool)
            .await
            .map_err(|source| TaskSequenceError::Unexpected(source.into()))?;
        task_sequence::advance(project, highest, connection)
            .await
            .inspect(|()| self.notify_changed())
    }

    async fn get_project(&self, query: GetProject) -> Result<Project, GetProjectError> {
        let mut state = self.state.lock().await;
        state.follow_catalogue();
        if let Some(project) = state.cache.get(&query.id) {
            return eligible(query, project);
        }
        #[cfg(test)]
        {
            state.reads += 1;
        }
        let connection =
            state
                .connection(&self.pool)
                .await
                .map_err(|source| GetProjectError::Unexpected {
                    context: "opening project store connection",
                    source: source.into(),
                })?;
        let project = self
            .compose_one(&query.id, connection)
            .await
            .map_err(|error| GetProjectError::Unexpected {
                context: error.context,
                source: error.source,
            })?
            .ok_or_else(|| GetProjectError::ProjectNotFound {
                id: query.id.clone(),
            })?;
        state.cache.remember(project.clone());
        eligible(query, project)
    }

    async fn get_projects(
        &self,
        ids: &BTreeSet<ProjectId>,
    ) -> Result<Vec<Project>, GetProjectError> {
        let mut state = self.state.lock().await;
        state.follow_catalogue();
        let mut found = Vec::with_capacity(ids.len());
        let mut missing = BTreeSet::new();
        for id in ids {
            if let Some(project) = state.cache.get(id) {
                found.push(project);
            } else {
                missing.insert(id.clone());
            }
        }
        if !missing.is_empty() {
            #[cfg(test)]
            {
                state.reads += 1;
            }
            let unexpected =
                |context, source: anyhow::Error| GetProjectError::Unexpected { context, source };
            let connection = state
                .connection(&self.pool)
                .await
                .map_err(|source| unexpected("opening project store connection", source.into()))?;
            let rows = settings_rows::get_many(&missing, connection)
                .await
                .map_err(|source| unexpected("reading referenced projects", source.into()))?;
            let catalogue = self
                .catalogue
                .projects_list()
                .await
                .map_err(|source| unexpected("reading the project catalogue", source.into()))?;
            let loaded = self
                .compose_all(rows, catalogue)
                .map_err(|source| unexpected("converting referenced projects", source.into()))?;
            for project in loaded {
                state.cache.remember(project.clone());
                found.push(project);
            }
        }
        found.sort_unstable_by(|left, right| left.id.cmp(&right.id));
        Ok(found)
    }

    async fn list_projects(
        &self,
        status: ProjectStatusFilter,
    ) -> Result<Vec<Project>, ListProjectsError> {
        let mut state = self.state.lock().await;
        state.follow_catalogue();
        if let Some(projects) = state.cache.list(status) {
            return Ok(projects);
        }
        #[cfg(test)]
        {
            state.reads += 1;
        }
        let unexpected =
            |context, source: anyhow::Error| ListProjectsError::Unexpected { context, source };
        let connection = state
            .connection(&self.pool)
            .await
            .map_err(|source| unexpected("opening project store connection", source.into()))?;
        let rows = settings_rows::list(connection)
            .await
            .map_err(|source| unexpected("listing projects", source.into()))?;
        let catalogue = self
            .catalogue
            .projects_list()
            .await
            .map_err(|source| unexpected("reading the project catalogue", source.into()))?;
        let mut projects = self
            .compose_all(rows, catalogue)
            .map_err(|source| unexpected("converting listed project", source.into()))?;
        projects.sort_by(|left, right| {
            left.title
                .as_ref()
                .to_lowercase()
                .cmp(&right.title.as_ref().to_lowercase())
                .then_with(|| left.id.cmp(&right.id))
        });
        let projects: Vec<Project> = projects
            .into_iter()
            .filter(|project| status.includes_paused() || project.status.is_active())
            .collect();
        state.cache.remember_list(status, &projects);
        Ok(projects)
    }

    async fn add_project(
        &self,
        fields: ProjectFields,
        home: &HomeDirectory,
    ) -> Result<Project, AddProjectError> {
        let mut state = self.state.lock().await;
        state.cache.clear();
        let connection =
            state
                .connection(&self.pool)
                .await
                .map_err(|source| AddProjectError::Unexpected {
                    context: "opening project store connection",
                    source: source.into(),
                })?;
        add_project::execute(self, fields, connection, home)
            .await
            .inspect(|_| self.notify_changed())
    }

    async fn update_project(&self, command: UpdateProject) -> Result<(), UpdateProjectError> {
        let mut state = self.state.lock().await;
        state.cache.clear();
        let connection = state.connection(&self.pool).await.map_err(|source| {
            UpdateProjectError::Unexpected {
                context: "opening project store connection",
                source: source.into(),
            }
        })?;
        update_project::execute(self, command, connection)
            .await
            .inspect(|()| self.notify_changed())
    }

    async fn pause_project(
        &self,
        project_id: ProjectId,
    ) -> Result<ProjectStateChange, PauseProjectError> {
        let mut state = self.state.lock().await;
        state.cache.clear();
        let connection =
            state
                .connection(&self.pool)
                .await
                .map_err(|source| PauseProjectError::Unexpected {
                    context: "opening project store connection",
                    source: source.into(),
                })?;
        state_change::pause(self, project_id, connection).await
    }

    async fn resume_project(
        &self,
        project_id: ProjectId,
        home: &HomeDirectory,
    ) -> Result<ProjectStateChange, ResumeProjectError> {
        let mut state = self.state.lock().await;
        state.cache.clear();
        let connection = state.connection(&self.pool).await.map_err(|source| {
            ResumeProjectError::Unexpected {
                context: "opening project store connection",
                source: source.into(),
            }
        })?;
        state_change::resume(self, project_id, connection, home).await
    }

    async fn rename_project(
        &self,
        command: RenameProject,
        expected: &Project,
        home: &HomeDirectory,
    ) -> Result<Project, RenameProjectError> {
        let mut state = self.state.lock().await;
        state.cache.clear();
        let connection = state.connection(&self.pool).await.map_err(|source| {
            RenameProjectError::Unexpected {
                context: "opening project store connection",
                source: source.into(),
            }
        })?;
        rename_project::execute(self, command, expected, connection, home)
            .await
            .inspect(|_| self.notify_changed())
    }

    async fn remove_project(&self, project_id: ProjectId) -> Result<(), RemoveProjectError> {
        let mut state = self.state.lock().await;
        state.cache.clear();
        let connection = state.connection(&self.pool).await.map_err(|source| {
            RemoveProjectError::Unexpected {
                context: "opening project store connection",
                source: source.into(),
            }
        })?;
        remove_project::execute(self, project_id, connection)
            .await
            .inspect(|()| self.notify_changed())
    }
}

#[cfg(test)]
mod contract;
