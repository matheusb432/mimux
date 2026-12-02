//! The tasks module's project catalogue over core's projects and profiles: pwf lists, registers,
//! pauses, resumes, renames, moves, and removes core's projects, so mimux's own views and every
//! other module follow, and reads its default scope from the box's active profile.

use std::{collections::BTreeMap, path::PathBuf, sync::Arc};

use anyhow::Context as _;
use mimux_application::{
    profiles::get_active_profile::{self, GetActiveProfileError},
    projects::{
        create_project::{self, CreateProjectError},
        delete_project::{self, DeleteProjectError},
        get_project::{self, GetProjectError},
        list_projects, pause_project,
        project_selection::{ProjectSelection, ProjectStateOutcome},
        resume_project,
        update_project::{self, UpdateProjectError},
    },
};
use mimux_models::{
    NewProject, Project, ProjectChanges, ProjectMuxSessionName, ProjectPath, ProjectStatus,
    ProjectUpdateWarnings, SetField,
};
use pwf_application::ports::project_catalogue::{
    CatalogueConflict, CatalogueFuture, CatalogueProject, CatalogueProjectDirectory,
    CatalogueProjectRegistration, ProjectCatalogue, ProjectCatalogueError,
};
use pwf_models::project::{ProjectCreatedAt, ProjectId, ProjectName};
use pwf_wire::project::ProjectScopeDefault;
use tokio::sync::{broadcast, watch};
use tokio_util::sync::CancellationToken;

use crate::{
    project_module_rows::HostedModuleProjectRows,
    state::{AppState, CommittedChange},
};

/// How many `<id>-<n>` session names registration tries after the lowercased ID.
const SESSION_NAME_SUFFIX_MAX: u32 = 99;

#[derive(Clone)]
pub(crate) struct CoreProjectCatalogue {
    state: AppState,
    changes: Arc<watch::Sender<u64>>,
}

impl CoreProjectCatalogue {
    pub(crate) fn new(state: AppState) -> Self {
        Self {
            state,
            changes: Arc::new(watch::channel(0).0),
        }
    }

    /// Advances the catalogue's change counter after each committed change to core's projects
    /// or profiles, until `shutdown`.
    pub(crate) fn follow_changes(
        &self,
        shutdown: CancellationToken,
    ) -> tokio::task::JoinHandle<()> {
        tokio::spawn(follow_committed_changes(
            self.state.committed_changes.subscribe(),
            Arc::clone(&self.changes),
            shutdown,
        ))
    }

    fn publish(&self) {
        self.state
            .committed_changes
            .publish(CommittedChange::ProjectCatalog);
    }

    async fn created_at(&self) -> anyhow::Result<BTreeMap<String, String>> {
        let rows: Vec<(String, String)> =
            sqlx::query_as("SELECT project_id, created_at FROM project")
                .fetch_all(&self.state.database)
                .await
                .context("reading project creation times")?;
        Ok(rows.into_iter().collect())
    }

    async fn list(&self) -> Result<Vec<CatalogueProject>, ProjectCatalogueError> {
        let projects = list_projects::execute(list_projects::ListProjects, &self.state.db)
            .await
            .map_err(|error| unexpected(error.into()))?;
        let created_at = self.created_at().await.map_err(unexpected)?;
        Ok(projects
            .iter()
            .filter_map(|project| match catalogue_project(project, &created_at) {
                Ok(project) => Some(project),
                Err(error) => {
                    tracing::warn!(
                        project = %project.id(),
                        error = format!("{error:#}"),
                        "the tasks module cannot take this project"
                    );
                    None
                }
            })
            .collect())
    }

    async fn get(&self, id: &ProjectId) -> Result<Option<CatalogueProject>, ProjectCatalogueError> {
        let core_id = core_project_id(id)?;
        let project = match get_project::execute(
            get_project::GetProject {
                project_id: core_id,
            },
            &self.state.db,
        )
        .await
        {
            Ok(project) => project,
            Err(GetProjectError::NotFound { .. }) => return Ok(None),
            Err(GetProjectError::Unexpected(error)) => return Err(unexpected(error)),
        };
        let created_at = self.created_at().await.map_err(unexpected)?;
        catalogue_project(&project, &created_at)
            .map(Some)
            .map_err(unexpected)
    }

    async fn get_present(&self, id: &ProjectId) -> Result<CatalogueProject, ProjectCatalogueError> {
        self.get(id)
            .await?
            .ok_or_else(|| ProjectCatalogueError::ProjectNotFound { id: id.clone() })
    }

    async fn register(
        &self,
        registration: CatalogueProjectRegistration,
    ) -> Result<CatalogueProject, ProjectCatalogueError> {
        let projects = list_projects::execute(list_projects::ListProjects, &self.state.db)
            .await
            .map_err(|error| unexpected(error.into()))?;
        if let Some(field) = registration_conflict(&projects, &registration) {
            return Err(ProjectCatalogueError::Conflict { field });
        }
        let mux_session_name = free_session_name(&projects, &registration.id)?;
        let project = NewProject::new(
            core_project_id(&registration.id)?,
            core_project_name(&registration.title)?,
            ProjectPath::try_new(registration.directory.into_path())
                .map_err(|error| unexpected(error.into()))?,
            mux_session_name,
        );
        create_project::execute(
            create_project::CreateProject {
                profile_id: None,
                project,
            },
            &self.state.db,
        )
        .await
        .map_err(|error| match error {
            CreateProjectError::AlreadyExists => ProjectCatalogueError::Conflict {
                field: CatalogueConflict::Id,
            },
            error => unexpected(error.into()),
        })?;
        self.publish();
        self.get_present(&registration.id).await
    }

    /// Registers in core each project the tasks module knew before core's list was the one list,
    /// from `tasks_legacy_projects`, at its source directory or else its task directory, paused
    /// when it was; registered and already present rows leave the table, and a project whose title
    /// or directories core holds elsewhere stays there with a warning.
    pub(crate) async fn register_legacy_projects(
        &self,
        home: &std::path::Path,
    ) -> anyhow::Result<()> {
        let rows: Vec<LegacyTasksProject> = sqlx::query_as(
            "SELECT project_id, title, source_directory, tasks_path, paused_at \
             FROM tasks_legacy_projects ORDER BY project_id",
        )
        .fetch_all(&self.state.database)
        .await
        .context("reading the tasks module's legacy projects")?;
        for (project_id, title, source_directory, tasks_path, paused_at) in rows {
            let id: ProjectId = project_id
                .parse()
                .with_context(|| format!("legacy project ID {project_id}"))?;
            let registered = match self.get(&id).await {
                Ok(Some(_)) => true,
                Ok(None) => {
                    self.register_legacy_project(&id, &title, source_directory, &tasks_path, home)
                        .await?
                }
                Err(error) => return Err(anyhow::anyhow!("{error}")),
            };
            if !registered {
                continue;
            }
            if paused_at.is_some() {
                self.pause(&id)
                    .await
                    .map_err(|error| anyhow::anyhow!("pausing {id}: {error}"))?;
            }
            sqlx::query("DELETE FROM tasks_legacy_projects WHERE project_id = ?1")
                .bind(&project_id)
                .execute(&self.state.database)
                .await
                .context("removing a registered legacy project")?;
        }
        Ok(())
    }

    async fn register_legacy_project(
        &self,
        id: &ProjectId,
        title: &str,
        source_directory: Option<String>,
        tasks_path: &str,
        home: &std::path::Path,
    ) -> anyhow::Result<bool> {
        let title = ProjectName::try_new(title).with_context(|| format!("legacy title of {id}"))?;
        let directories = source_directory
            .iter()
            .map(String::as_str)
            .chain([tasks_path])
            .map(|stored| match stored.strip_prefix("~/") {
                Some(relative) => home.join(relative),
                None => PathBuf::from(stored),
            });
        for directory in directories {
            let Ok(directory) = CatalogueProjectDirectory::try_new(directory) else {
                continue;
            };
            match self
                .register(CatalogueProjectRegistration {
                    id: id.clone(),
                    title: title.clone(),
                    directory,
                })
                .await
            {
                Ok(_) => {
                    tracing::info!(project = %id, "registered a tasks project in core's project list");
                    return Ok(true);
                }
                Err(ProjectCatalogueError::Conflict {
                    field: CatalogueConflict::Directory,
                }) => {}
                Err(ProjectCatalogueError::Conflict { field }) => {
                    tracing::warn!(project = %id, %field, "a tasks project stays out of core's project list: another project holds its {field}");
                    return Ok(false);
                }
                Err(error) => return Err(anyhow::anyhow!("registering {id}: {error}")),
            }
        }
        tracing::warn!(project = %id, "a tasks project stays out of core's project list: other projects hold its directories");
        Ok(false)
    }

    async fn update(
        &self,
        id: &ProjectId,
        changes: ProjectChanges,
        conflict: CatalogueConflict,
    ) -> Result<CatalogueProject, ProjectCatalogueError> {
        let acknowledged_warnings = ProjectUpdateWarnings::derive(&changes);
        let result = update_project::execute(
            update_project::UpdateProject {
                project_id: core_project_id(id)?,
                changes,
                acknowledged_warnings,
            },
            &self.state.db,
        )
        .await;
        match result {
            Ok(()) => self.publish(),
            Err(UpdateProjectError::NoChanges) => {}
            Err(UpdateProjectError::NotFound { .. }) => {
                return Err(ProjectCatalogueError::ProjectNotFound { id: id.clone() });
            }
            Err(UpdateProjectError::Conflict) => {
                return Err(ProjectCatalogueError::Conflict { field: conflict });
            }
            Err(error) => return Err(unexpected(error.into())),
        }
        self.get_present(id).await
    }

    async fn pause(&self, id: &ProjectId) -> Result<CatalogueProject, ProjectCatalogueError> {
        let result = pause_project::execute(
            pause_project::PauseProject {
                selection: ProjectSelection::Id(core_project_id(id)?),
            },
            &self.state.db,
        )
        .await;
        match result {
            Ok(outcomes) => {
                if outcomes
                    .iter()
                    .any(|outcome| outcome.outcome == ProjectStateOutcome::Changed)
                {
                    self.publish();
                }
            }
            Err(pause_project::PauseProjectError::NotFound { .. }) => {
                return Err(ProjectCatalogueError::ProjectNotFound { id: id.clone() });
            }
            Err(error) => return Err(unexpected(error.into())),
        }
        self.get_present(id).await
    }

    async fn resume(&self, id: &ProjectId) -> Result<CatalogueProject, ProjectCatalogueError> {
        let result = resume_project::execute(
            resume_project::ResumeProject {
                selection: ProjectSelection::Id(core_project_id(id)?),
            },
            &self.state.db,
        )
        .await;
        match result {
            Ok(outcomes) => {
                if outcomes
                    .iter()
                    .any(|outcome| outcome.outcome == ProjectStateOutcome::Changed)
                {
                    self.publish();
                }
            }
            Err(resume_project::ResumeProjectError::NotFound { .. }) => {
                return Err(ProjectCatalogueError::ProjectNotFound { id: id.clone() });
            }
            Err(error) => return Err(unexpected(error.into())),
        }
        self.get_present(id).await
    }

    async fn remove(&self, id: &ProjectId) -> Result<(), ProjectCatalogueError> {
        delete_project::execute(
            delete_project::DeleteProject {
                project_id: core_project_id(id)?,
            },
            &self.state.db,
            &HostedModuleProjectRows,
        )
        .await
        .map_err(|error| match error {
            DeleteProjectError::NotFound { .. } => {
                ProjectCatalogueError::ProjectNotFound { id: id.clone() }
            }
            DeleteProjectError::Unexpected(error) => unexpected(error),
        })?;
        self.publish();
        Ok(())
    }

    async fn scope_default(&self) -> Result<Option<ProjectScopeDefault>, ProjectCatalogueError> {
        let mut connection = self
            .state
            .database
            .acquire()
            .await
            .map_err(|error| unexpected(error.into()))?;
        let profile = match get_active_profile::execute(
            get_active_profile::GetActiveProfile,
            &mut connection,
        )
        .await
        {
            Ok(profile) => profile,
            Err(GetActiveProfileError::NoActiveProfile) => return Ok(None),
            Err(GetActiveProfileError::Unexpected(error)) => return Err(unexpected(error)),
        };
        let projects = profile
            .projects()
            .iter()
            .map(|project| ProjectId::try_new(project.id().as_ref()))
            .collect::<Result<_, _>>()
            .map_err(|error| unexpected(error.into()))?;
        Ok(Some(ProjectScopeDefault {
            profile_name: profile.name().as_str().to_owned(),
            projects,
        }))
    }
}

async fn follow_committed_changes(
    mut committed: broadcast::Receiver<CommittedChange>,
    changes: Arc<watch::Sender<u64>>,
    shutdown: CancellationToken,
) {
    loop {
        let received = tokio::select! {
            () = shutdown.cancelled() => return,
            received = committed.recv() => received,
        };
        if matches!(received, Err(broadcast::error::RecvError::Closed)) {
            return;
        }
        if moves_catalogue(&received) {
            changes.send_modify(|generation| *generation = generation.wrapping_add(1));
        }
    }
}

/// A missed change may have been one, so a lagging receiver counts as a change.
const fn moves_catalogue(received: &Result<CommittedChange, broadcast::error::RecvError>) -> bool {
    matches!(
        received,
        Ok(CommittedChange::ProjectCatalog
            | CommittedChange::ProfileMembership(_)
            | CommittedChange::ProfileSettings)
            | Err(broadcast::error::RecvError::Lagged(_))
    )
}

fn unexpected(error: anyhow::Error) -> ProjectCatalogueError {
    ProjectCatalogueError::Unexpected(error)
}

fn core_project_id(id: &ProjectId) -> Result<mimux_models::ProjectId, ProjectCatalogueError> {
    mimux_models::ProjectId::try_new(id.to_string()).map_err(|error| unexpected(error.into()))
}

fn core_project_name(
    title: &ProjectName,
) -> Result<mimux_models::ProjectName, ProjectCatalogueError> {
    mimux_models::ProjectName::try_new(title.to_string()).map_err(|error| unexpected(error.into()))
}

/// A row of `tasks_legacy_projects`: ID, title, source directory, task directory, and pause time.
type LegacyTasksProject = (String, String, Option<String>, String, Option<String>);

/// Core's project as the tasks module reads it.
fn catalogue_project(
    project: &Project,
    created_at: &BTreeMap<String, String>,
) -> anyhow::Result<CatalogueProject> {
    let id = ProjectId::try_new(project.id().as_ref())?;
    let created_at = created_at
        .get(project.id().as_ref())
        .with_context(|| format!("project {id} has no creation time"))?;
    Ok(CatalogueProject {
        title: ProjectName::try_new(project.display_name().as_ref())?,
        directory: CatalogueProjectDirectory::try_new(PathBuf::from(project.path().as_path()))?,
        status: tasks_project_status(project.status()),
        created_at: ProjectCreatedAt::try_new(created_at.clone())?,
        id,
    })
}

const fn tasks_project_status(status: ProjectStatus) -> pwf_models::project::ProjectStatus {
    match status {
        ProjectStatus::Active => pwf_models::project::ProjectStatus::Active,
        ProjectStatus::Paused { .. } => pwf_models::project::ProjectStatus::Paused,
        ProjectStatus::Unmanaged { .. } => pwf_models::project::ProjectStatus::Unmanaged,
    }
}

fn registration_conflict(
    projects: &[Project],
    registration: &CatalogueProjectRegistration,
) -> Option<CatalogueConflict> {
    projects.iter().find_map(|project| {
        if project.id().as_ref() == registration.id.as_ref() {
            Some(CatalogueConflict::Id)
        } else if project
            .display_name()
            .as_ref()
            .eq_ignore_ascii_case(registration.title.as_ref())
        {
            Some(CatalogueConflict::Title)
        } else if project.path().as_path() == registration.directory.as_path() {
            Some(CatalogueConflict::Directory)
        } else {
            None
        }
    })
}

/// The lowercased ID, or the first free `<id>-<n>` when another project's session holds it.
fn free_session_name(
    projects: &[Project],
    id: &ProjectId,
) -> Result<ProjectMuxSessionName, ProjectCatalogueError> {
    let base = id.as_ref().to_lowercase();
    let taken = |candidate: &str| {
        projects
            .iter()
            .any(|project| project.mux_session_name().as_ref() == candidate)
    };
    let candidate = std::iter::once(base.clone())
        .chain((2..=SESSION_NAME_SUFFIX_MAX).map(|suffix| format!("{base}-{suffix}")))
        .find(|candidate| !taken(candidate))
        .ok_or_else(|| {
            unexpected(anyhow::anyhow!(
                "every session name from {base} to {base}-{SESSION_NAME_SUFFIX_MAX} is taken"
            ))
        })?;
    ProjectMuxSessionName::try_new(candidate).map_err(|error| unexpected(error.into()))
}

impl ProjectCatalogue for CoreProjectCatalogue {
    fn projects_list(
        &self,
    ) -> CatalogueFuture<'_, Result<Vec<CatalogueProject>, ProjectCatalogueError>> {
        Box::pin(self.list())
    }

    fn project_get<'a>(
        &'a self,
        id: &'a ProjectId,
    ) -> CatalogueFuture<'a, Result<Option<CatalogueProject>, ProjectCatalogueError>> {
        Box::pin(self.get(id))
    }

    fn project_register(
        &self,
        registration: CatalogueProjectRegistration,
    ) -> CatalogueFuture<'_, Result<CatalogueProject, ProjectCatalogueError>> {
        Box::pin(self.register(registration))
    }

    fn project_pause<'a>(
        &'a self,
        id: &'a ProjectId,
    ) -> CatalogueFuture<'a, Result<CatalogueProject, ProjectCatalogueError>> {
        Box::pin(self.pause(id))
    }

    fn project_resume<'a>(
        &'a self,
        id: &'a ProjectId,
    ) -> CatalogueFuture<'a, Result<CatalogueProject, ProjectCatalogueError>> {
        Box::pin(self.resume(id))
    }

    fn project_remove<'a>(
        &'a self,
        id: &'a ProjectId,
    ) -> CatalogueFuture<'a, Result<(), ProjectCatalogueError>> {
        Box::pin(self.remove(id))
    }

    fn project_title_set<'a>(
        &'a self,
        id: &'a ProjectId,
        title: ProjectName,
    ) -> CatalogueFuture<'a, Result<CatalogueProject, ProjectCatalogueError>> {
        Box::pin(async move {
            let changes = ProjectChanges {
                display_name: SetField::Set(core_project_name(&title)?),
                ..ProjectChanges::default()
            };
            self.update(id, changes, CatalogueConflict::Title).await
        })
    }

    fn project_directory_set<'a>(
        &'a self,
        id: &'a ProjectId,
        directory: CatalogueProjectDirectory,
    ) -> CatalogueFuture<'a, Result<CatalogueProject, ProjectCatalogueError>> {
        Box::pin(async move {
            let path = ProjectPath::try_new(directory.into_path())
                .map_err(|error| unexpected(error.into()))?;
            let changes = ProjectChanges {
                directory: SetField::Set(path),
                ..ProjectChanges::default()
            };
            self.update(id, changes, CatalogueConflict::Directory).await
        })
    }

    fn scope_default_get(
        &self,
    ) -> CatalogueFuture<'_, Result<Option<ProjectScopeDefault>, ProjectCatalogueError>> {
        Box::pin(self.scope_default())
    }

    fn changes_subscribe(&self) -> watch::Receiver<u64> {
        self.changes.subscribe()
    }
}

#[cfg(test)]
mod tests {
    use pwf_application::ports::project_catalogue::{
        CatalogueConflict, CatalogueProjectDirectory, CatalogueProjectRegistration,
    };

    use super::{free_session_name, registration_conflict};

    fn project(id: &str, title: &str, directory: &str, session: &str) -> mimux_models::Project {
        mimux_models::Project::new(
            mimux_models::ProjectId::try_new(id.to_owned()).unwrap(),
            mimux_models::ProjectName::try_new(title.to_owned()).unwrap(),
            mimux_models::ProjectMuxSessionName::try_new(session.to_owned()).unwrap(),
            mimux_models::ProjectPath::try_new(directory.into()).unwrap(),
            None,
            mimux_models::ProjectStatus::Active,
        )
    }

    fn registration(id: &str, title: &str, directory: &str) -> CatalogueProjectRegistration {
        CatalogueProjectRegistration {
            id: id.parse().unwrap(),
            title: pwf_models::project::ProjectName::try_new(title).unwrap(),
            directory: CatalogueProjectDirectory::try_new(directory.into()).unwrap(),
        }
    }

    #[test]
    fn registration_names_the_field_another_project_holds() {
        let projects = [project("FOO", "Foo", "/work/foo", "foo")];
        assert_eq!(
            registration_conflict(&projects, &registration("FOO", "Other", "/work/other")),
            Some(CatalogueConflict::Id)
        );
        assert_eq!(
            registration_conflict(&projects, &registration("BAR", "foo", "/work/bar")),
            Some(CatalogueConflict::Title)
        );
        assert_eq!(
            registration_conflict(&projects, &registration("BAR", "Bar", "/work/foo")),
            Some(CatalogueConflict::Directory)
        );
        assert_eq!(
            registration_conflict(&projects, &registration("BAR", "Bar", "/work/bar")),
            None
        );
    }

    #[test]
    fn registration_takes_the_first_free_session_name() {
        let id = "FOO".parse().unwrap();
        assert_eq!(free_session_name(&[], &id).unwrap().as_ref(), "foo");
        let projects = [
            project("BAR", "Bar", "/work/bar", "foo"),
            project("BAZ", "Baz", "/work/baz", "foo-2"),
        ];
        assert_eq!(free_session_name(&projects, &id).unwrap().as_ref(), "foo-3");
    }
}
