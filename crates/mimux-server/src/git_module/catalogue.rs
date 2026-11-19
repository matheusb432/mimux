//! Core's project list as the git module's project catalogue: the module reads core's projects
//! and the active profile through it, and registers, pauses and resumes core's projects, which
//! every module and the GUI follow.

use std::{collections::BTreeSet, path::PathBuf};

use anyhow::Context as _;
use futures_util::future::BoxFuture;
use gtl_models::projects::{catalogue, scope::ProjectScope};
use gtl_server::{
    NewCatalogueProject, ProjectCatalogue, ProjectCatalogueAccessError,
    RegisterCatalogueProjectError, SetCatalogueProjectStatusError,
};
use mimux_application::{
    profiles::get_active_profile::{self, GetActiveProfileError},
    projects::{
        create_project::{self, CreateProjectError},
        get_project, list_projects,
        pause_project::{self, PauseProjectError},
        project_selection::{ProjectOutcome, ProjectSelection, ProjectStateOutcome},
        resume_project::{self, ResumeProjectError},
        set_project_management,
    },
};
use mimux_models::{
    NewProject, Project, ProjectColor, ProjectGitRemote, ProjectGroups, ProjectId,
    ProjectMuxSessionName, ProjectName, ProjectPath,
};
use tokio::sync::{broadcast, watch};

use crate::state::{AppState, CommittedChange, CommittedChanges};

/// Core's projects and profiles, read and written through core's operations.
pub(crate) struct CoreProjectCatalogue {
    db: mimux_infra::app_db::SqliteAppDb,
    database: sqlx::SqlitePool,
    committed_changes: CommittedChanges,
    changes: watch::Sender<u64>,
}

impl CoreProjectCatalogue {
    /// Follows core's project and profile commits, which move the catalogue's change counter.
    pub(crate) fn start(state: &AppState) -> std::sync::Arc<Self> {
        let core_catalogue = std::sync::Arc::new(Self {
            db: state.db.clone(),
            database: state.database.clone(),
            committed_changes: state.committed_changes.clone(),
            changes: watch::Sender::new(0),
        });
        tokio::spawn(follow_committed_changes(
            state.committed_changes.subscribe(),
            core_catalogue.changes.clone(),
        ));
        core_catalogue
    }

    fn published(&self) {
        self.committed_changes
            .publish(CommittedChange::ProjectCatalog);
    }

    async fn projects(&self) -> Result<Vec<catalogue::Project>, ProjectCatalogueAccessError> {
        let projects = list_projects::execute(list_projects::ListProjects, &self.db)
            .await
            .map_err(|error| ProjectCatalogueAccessError::Unavailable(error.into()))?;
        projects.iter().map(git_project).collect()
    }

    async fn register(
        &self,
        project: &NewCatalogueProject,
    ) -> Result<(), RegisterCatalogueProjectError> {
        let held = list_projects::execute(list_projects::ListProjects, &self.db)
            .await
            .map_err(|error| ProjectCatalogueAccessError::Unavailable(error.into()))?;
        let id = core_id(&project.id)?;
        let sessions: BTreeSet<String> = held
            .iter()
            .map(|held| held.mux_session_name().to_string())
            .collect();
        let mut new = NewProject::new(
            id,
            ProjectName::try_new(project.metadata.title.to_string()).map_err(invalid)?,
            ProjectPath::try_new(PathBuf::from(project.metadata.source.to_string()))
                .map_err(invalid)?,
            free_session_name(&project.id, &sessions)?,
        );
        new.color = project
            .metadata
            .color
            .as_ref()
            .and_then(|color| ProjectColor::try_new(color.as_ref()).ok());
        new.git_remote = project
            .metadata
            .git_remote
            .as_ref()
            .map(|remote| ProjectGitRemote::try_new(remote.to_string()))
            .transpose()
            .map_err(invalid)?;
        new.groups = ProjectGroups::try_new(
            project
                .metadata
                .groups
                .as_slice()
                .iter()
                .map(ToString::to_string)
                .collect(),
        )
        .map_err(invalid)?;
        new.include_in_full_export = project.include_in_full_export;
        create_project::execute(
            create_project::CreateProject {
                profile_id: None,
                project: new,
            },
            &self.db,
        )
        .await
        .map_err(|error| match error {
            CreateProjectError::AlreadyExists => RegisterCatalogueProjectError::Conflict,
            error => ProjectCatalogueAccessError::Unavailable(error.into()).into(),
        })?;
        self.published();
        Ok(())
    }

    async fn set_status(
        &self,
        id: &catalogue::ProjectId,
        status: catalogue::ProjectStatus,
    ) -> Result<catalogue::ProjectMutationOutcome, SetCatalogueProjectStatusError> {
        let project_id = core_id(id)?;
        let outcome = match status {
            catalogue::ProjectStatus::Paused => {
                match pause_project::execute(
                    pause_project::PauseProject {
                        selection: ProjectSelection::Id(project_id),
                    },
                    &self.db,
                )
                .await
                {
                    Ok(outcomes) => mutation_outcome(&outcomes),
                    Err(PauseProjectError::NotFound { .. }) => {
                        return Err(SetCatalogueProjectStatusError::NotFound);
                    }
                    Err(error) => return Err(unavailable(error).into()),
                }
            }
            catalogue::ProjectStatus::Active => {
                match resume_project::execute(
                    resume_project::ResumeProject {
                        selection: ProjectSelection::Id(project_id),
                    },
                    &self.db,
                )
                .await
                {
                    Ok(outcomes) => mutation_outcome(&outcomes),
                    Err(ResumeProjectError::NotFound { .. }) => {
                        return Err(SetCatalogueProjectStatusError::NotFound);
                    }
                    Err(error) => return Err(unavailable(error).into()),
                }
            }
        };
        if outcome == catalogue::ProjectMutationOutcome::Changed {
            self.published();
        }
        Ok(outcome)
    }

    /// Registers in core each project the git module knew before core's list was the one list,
    /// from `git_legacy_projects`, with its remote, color, groups, export choice, pause and
    /// management; registered and already present rows leave the table, and a project whose title
    /// or directory core holds elsewhere stays there with a warning.
    pub(crate) async fn register_legacy_projects(
        &self,
        home: &std::path::Path,
    ) -> anyhow::Result<()> {
        let rows: Vec<LegacyGitProject> = sqlx::query_as(
            "SELECT id, title, source_value, git_remote, color, export_include_in_all, groups_json, \
             paused_at, unmanaged_at FROM git_legacy_projects ORDER BY id",
        )
        .fetch_all(&self.database)
        .await
        .context("reading the git module's legacy projects")?;
        for row in rows {
            let project_id = ProjectId::try_new(row.id.clone())
                .with_context(|| format!("legacy project ID {}", row.id))?;
            let present = get_project::execute(
                get_project::GetProject {
                    project_id: project_id.clone(),
                },
                &self.db,
            )
            .await
            .is_ok();
            if !present && !self.register_legacy_project(project_id, &row, home).await? {
                continue;
            }
            sqlx::query("DELETE FROM git_legacy_projects WHERE id = ?1")
                .bind(&row.id)
                .execute(&self.database)
                .await
                .context("removing a registered legacy project")?;
        }
        Ok(())
    }

    /// Registers one legacy project, or reports that another project holds its title or directory.
    async fn register_legacy_project(
        &self,
        project_id: ProjectId,
        row: &LegacyGitProject,
        home: &std::path::Path,
    ) -> anyhow::Result<bool> {
        let directory = row.source_value.strip_prefix("~/").map_or_else(
            || PathBuf::from(&row.source_value),
            |relative| home.join(relative),
        );
        let held = list_projects::execute(list_projects::ListProjects, &self.db).await?;
        let catalogue_id = catalogue::ProjectId::try_new(row.id.clone())
            .map_err(|error| anyhow::anyhow!("{error}"))?;
        let sessions: BTreeSet<String> = held
            .iter()
            .map(|project| project.mux_session_name().to_string())
            .collect();
        let mut new = NewProject::new(
            project_id.clone(),
            ProjectName::try_new(row.title.clone())?,
            ProjectPath::try_new(directory)?,
            free_session_name(&catalogue_id, &sessions)
                .map_err(|error| anyhow::anyhow!("{error}"))?,
        );
        new.color = row
            .color
            .as_deref()
            .and_then(|color| ProjectColor::try_new(color).ok());
        new.git_remote = row
            .git_remote
            .clone()
            .and_then(|remote| ProjectGitRemote::try_new(remote).ok());
        new.groups =
            ProjectGroups::try_new(serde_json::from_str(&row.groups_json).unwrap_or_default())
                .unwrap_or_default();
        new.include_in_full_export = row.export_include_in_all != Some(0);
        let clashes = held.iter().any(|project| {
            project
                .display_name()
                .as_ref()
                .eq_ignore_ascii_case(new.display_name.as_ref())
                || project.path() == &new.directory
        });
        if clashes {
            tracing::warn!(project = %row.id, "a git project stays out of core's project list: another project holds its title or directory");
            return Ok(false);
        }
        if let Err(error) = create_project::execute(
            create_project::CreateProject {
                profile_id: None,
                project: new,
            },
            &self.db,
        )
        .await
        {
            tracing::warn!(project = %row.id, error = %error, "a git project stays out of core's project list");
            return Ok(false);
        }
        tracing::info!(project = %row.id, "registered a git project in core's project list");
        if row.paused_at.is_some() {
            pause_project::execute(
                pause_project::PauseProject {
                    selection: ProjectSelection::Id(project_id.clone()),
                },
                &self.db,
            )
            .await?;
        }
        if row.unmanaged_at.is_some() {
            set_project_management::execute(
                set_project_management::SetProjectManagement {
                    project_id,
                    managed: false,
                },
                &self.db,
            )
            .await?;
        }
        self.published();
        Ok(true)
    }

    async fn default_scope(&self) -> Result<Option<ProjectScope>, ProjectCatalogueAccessError> {
        let mut connection = self.database.acquire().await.map_err(unavailable)?;
        let profile = match get_active_profile::execute(
            get_active_profile::GetActiveProfile,
            &mut connection,
        )
        .await
        {
            Ok(profile) => profile,
            Err(GetActiveProfileError::NoActiveProfile) => return Ok(None),
            Err(error) => return Err(unavailable(error)),
        };
        let ids = profile
            .projects()
            .iter()
            .map(|project| catalogue::ProjectId::try_new(project.id().to_string()))
            .collect::<Result<Vec<_>, _>>()
            .map_err(invalid)?;
        ProjectScope::try_new(ids).map(Some).map_err(invalid)
    }
}

impl ProjectCatalogue for CoreProjectCatalogue {
    fn list_catalogue_projects(
        &self,
    ) -> BoxFuture<'_, Result<Vec<catalogue::Project>, ProjectCatalogueAccessError>> {
        Box::pin(self.projects())
    }

    fn get_catalogue_project<'a>(
        &'a self,
        id: &'a catalogue::ProjectId,
    ) -> BoxFuture<'a, Result<Option<catalogue::Project>, ProjectCatalogueAccessError>> {
        Box::pin(async move {
            let project_id = core_id(id)?;
            match get_project::execute(get_project::GetProject { project_id }, &self.db).await {
                Ok(project) => git_project(&project).map(Some),
                Err(get_project::GetProjectError::NotFound { .. }) => Ok(None),
                Err(error) => Err(unavailable(error)),
            }
        })
    }

    fn register_catalogue_project<'a>(
        &'a self,
        project: &'a NewCatalogueProject,
    ) -> BoxFuture<'a, Result<(), RegisterCatalogueProjectError>> {
        Box::pin(self.register(project))
    }

    fn set_catalogue_project_status<'a>(
        &'a self,
        id: &'a catalogue::ProjectId,
        status: catalogue::ProjectStatus,
    ) -> BoxFuture<'a, Result<catalogue::ProjectMutationOutcome, SetCatalogueProjectStatusError>>
    {
        Box::pin(self.set_status(id, status))
    }

    fn get_catalogue_default_scope(
        &self,
    ) -> BoxFuture<'_, Result<Option<ProjectScope>, ProjectCatalogueAccessError>> {
        Box::pin(self.default_scope())
    }

    fn subscribe_catalogue_changes(&self) -> watch::Receiver<u64> {
        self.changes.subscribe()
    }
}

/// Moves `changes` after each commit to core's projects or profiles, until the server stops
/// publishing commits.
async fn follow_committed_changes(
    mut committed: broadcast::Receiver<CommittedChange>,
    changes: watch::Sender<u64>,
) {
    loop {
        let moved = match committed.recv().await {
            Ok(
                CommittedChange::ProjectCatalog
                | CommittedChange::ProfileMembership(_)
                | CommittedChange::ProfileSettings,
            )
            | Err(broadcast::error::RecvError::Lagged(_)) => true,
            Ok(_) => false,
            Err(broadcast::error::RecvError::Closed) => break,
        };
        if moved {
            changes.send_modify(|generation| *generation += 1);
        }
    }
}

/// A row of `git_legacy_projects`, which core's one-time registration reads.
#[derive(sqlx::FromRow)]
struct LegacyGitProject {
    id: String,
    title: String,
    source_value: String,
    git_remote: Option<String>,
    color: Option<String>,
    export_include_in_all: Option<i64>,
    groups_json: String,
    paused_at: Option<String>,
    unmanaged_at: Option<String>,
}

/// A core change's outcome as the git module reports it.
fn mutation_outcome(outcomes: &[ProjectOutcome]) -> catalogue::ProjectMutationOutcome {
    if outcomes
        .iter()
        .any(|outcome| outcome.outcome == ProjectStateOutcome::Changed)
    {
        catalogue::ProjectMutationOutcome::Changed
    } else {
        catalogue::ProjectMutationOutcome::Unchanged
    }
}

/// Core's project as the git module reads it; any status other than active pauses the project
/// for the module.
fn git_project(project: &Project) -> Result<catalogue::Project, ProjectCatalogueAccessError> {
    Ok(catalogue::Project {
        id: catalogue::ProjectId::try_new(project.id().to_string()).map_err(invalid)?,
        metadata: catalogue::ProjectMetadata {
            title: project
                .display_name()
                .to_string()
                .try_into()
                .map_err(invalid)?,
            source: project
                .path()
                .as_path()
                .to_string_lossy()
                .into_owned()
                .try_into()
                .map_err(invalid)?,
            git_remote: project
                .git_remote()
                .map(|remote| remote.as_str().parse())
                .transpose()
                .map_err(invalid)?,
            color: project
                .configured_color()
                .and_then(|color| color.to_string().try_into().ok()),
            groups: catalogue::ProjectGroups::try_new(
                project
                    .groups()
                    .iter()
                    .map(|group| catalogue::ProjectGroupName::try_new(group.as_str().to_owned()))
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(invalid)?,
            )
            .map_err(invalid)?,
        },
        status: if project.is_active() {
            catalogue::ProjectStatus::Active
        } else {
            catalogue::ProjectStatus::Paused
        },
    })
}

fn core_id(id: &catalogue::ProjectId) -> Result<ProjectId, ProjectCatalogueAccessError> {
    ProjectId::try_new(id.to_string()).map_err(invalid)
}

/// The project's lowercased ID, or the first `<id>-<n>` no project's session holds.
fn free_session_name(
    id: &catalogue::ProjectId,
    held: &BTreeSet<String>,
) -> Result<ProjectMuxSessionName, ProjectCatalogueAccessError> {
    let base = id.as_ref().to_ascii_lowercase();
    let name = std::iter::once(base.clone())
        .chain((2..).map(|suffix| format!("{base}-{suffix}")))
        .take(held.len() + 1)
        .find(|name| !held.contains(name))
        .context("every session name for the project is taken")
        .map_err(ProjectCatalogueAccessError::Unavailable)?;
    ProjectMuxSessionName::try_new(name).map_err(invalid)
}

fn unavailable(
    error: impl std::error::Error + Send + Sync + 'static,
) -> ProjectCatalogueAccessError {
    ProjectCatalogueAccessError::Unavailable(error.into())
}

fn invalid(error: impl std::fmt::Display) -> ProjectCatalogueAccessError {
    ProjectCatalogueAccessError::InvalidData(anyhow::anyhow!("{error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_registered_project_takes_its_lowercased_id_or_the_first_free_numbered_session() {
        let id = catalogue::ProjectId::try_new("GT".to_owned()).unwrap();
        let held = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect();

        assert_eq!(
            free_session_name(&id, &held(&[])).unwrap().to_string(),
            "gt"
        );
        assert_eq!(
            free_session_name(&id, &held(&["gt", "gt-2"]))
                .unwrap()
                .to_string(),
            "gt-3"
        );
    }
}
