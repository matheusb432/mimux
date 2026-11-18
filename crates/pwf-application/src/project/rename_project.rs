use std::path::PathBuf;

use pwf_models::{
    project::{HomeDirectory, ProjectId, ProjectIdentity, ProjectName, ProjectTasks},
    task::TaskId,
};
use pwf_wire::{
    project::{GetProject, ProjectFields, ProjectStatusFilter, RenameProject},
    task::StoredBlockedBy,
};

use super::{
    Project, TaskLocationError,
    get_project::{self, GetProjectError},
    runtime_path,
};
use crate::ports::{
    project_store::ProjectStore,
    project_task_files::{
        ProjectTaskFilesClient, ProjectTaskFilesRenameCommit, StagedProjectTaskFilesRename,
    },
    task_vault::TaskVault,
};

#[derive(Debug, thiserror::Error)]
pub enum RenameProjectError {
    #[error("cannot change project {project_id} ID while other projects reference it; dependent tasks: {}", dependents.iter().map(ToString::to_string).collect::<Vec<_>>().join(", "))]
    ExternalDependents {
        project_id: ProjectId,
        dependents: Vec<TaskId>,
    },
    #[error(
        "cannot verify project rename dependencies: task {task} has malformed blocked_by metadata"
    )]
    MalformedDependencies { task: TaskId },
    #[error("project rename failed: project not found: {id}")]
    SourceProjectNotFound { id: ProjectId },
    #[error("project rename failed: project changed while task files were staged: {id}")]
    SourceProjectChanged { id: ProjectId },
    #[error("project rename failed: project id already exists: {id}")]
    DestinationProjectIdExists { id: ProjectId },
    #[error("project rename failed: project title already exists: {title}")]
    DestinationProjectTitleExists { title: ProjectName },
    #[error(
        "project task directory {} lies inside project {project}'s task directory",
        path.display()
    )]
    DestinationInsideProject { path: PathBuf, project: ProjectId },
    #[error(
        "project task directory {} lies inside its current task directory",
        path.display()
    )]
    DestinationInsideSource { path: PathBuf },
    #[error(
        "project task directory {} already exists and is not empty",
        path.display()
    )]
    DestinationOccupied { path: PathBuf },
    #[error("project rename failed: {0}")]
    TaskLocation(#[from] TaskLocationError),
    #[error("project rename failed: {context}: {source}")]
    Unexpected {
        context: &'static str,
        #[source]
        source: anyhow::Error,
    },
    #[error("project rename staging failed: {source}")]
    StageTaskFiles {
        #[source]
        source: anyhow::Error,
    },
    #[error("{rename_error}; removing staging directory failed: {discard_error}")]
    DiscardTaskFiles {
        rename_error: Box<Self>,
        discard_error: anyhow::Error,
    },
    #[error(
        "project rename committed with filesystem backup retained at {}: {source}; registry remains renamed",
        path.display()
    )]
    BackupRetained {
        path: PathBuf,
        #[source]
        source: anyhow::Error,
    },
    #[error("project rename filesystem commit failed: {commit_error}; registry rollback succeeded")]
    TaskFilesCommitRolledBack { commit_error: anyhow::Error },
    #[error(
        "project rename filesystem commit failed: {commit_error}; registry rollback failed: {rollback_error}"
    )]
    TaskFilesCommitRollbackFailed {
        commit_error: anyhow::Error,
        rollback_error: Box<Self>,
    },
}

/// Replaces one managed project's registry identity, locations, and task files.
#[cqrsy::command]
pub async fn execute(
    command: RenameProject,
    project_store: &impl ProjectStore,
    task_files: &impl ProjectTaskFilesClient,
    tasks: &impl TaskVault,
    home: &HomeDirectory,
) -> Result<Project, RenameProjectError> {
    let current = get_project::execute(
        GetProject {
            id: command.current_id.clone(),
            status: ProjectStatusFilter::IncludingPaused,
        },
        project_store,
    )
    .await
    .map_err(get_project_error)?;
    if current.id != command.fields.id {
        reject_external_dependents(&current.id, project_store, tasks).await?;
    }
    let source_tasks = resolve_tasks_path(&current.id, &current.tasks, home)?;
    let destination_tasks = resolve_tasks_path(&command.fields.id, &command.fields.tasks, home)?;
    if destination_tasks != source_tasks && destination_tasks.starts_with(&source_tasks) {
        return Err(RenameProjectError::DestinationInsideSource {
            path: destination_tasks,
        });
    }
    reject_destination_inside_other_project(&current.id, &destination_tasks, project_store, home)
        .await?;
    if destination_tasks != source_tasks
        && !task_files
            .destination_is_available(&destination_tasks)
            .map_err(|source| RenameProjectError::StageTaskFiles {
                source: anyhow::Error::new(source),
            })?
    {
        return Err(RenameProjectError::DestinationOccupied {
            path: destination_tasks,
        });
    }
    let current_identity = ProjectIdentity::new(current.id.clone(), current.title.clone());
    let next_identity =
        ProjectIdentity::new(command.fields.id.clone(), command.fields.title.clone());
    let staged = task_files
        .stage_project_rename(
            &source_tasks,
            &destination_tasks,
            &current_identity,
            &next_identity,
        )
        .map_err(|source| RenameProjectError::StageTaskFiles {
            source: anyhow::Error::new(source),
        })?;
    let renamed = match project_store.rename_project(command, &current, home).await {
        Ok(renamed) => renamed,
        Err(rename_error) => {
            return match staged.discard() {
                Ok(()) => Err(rename_error),
                Err(discard_error) => Err(RenameProjectError::DiscardTaskFiles {
                    rename_error: Box::new(rename_error),
                    discard_error: anyhow::Error::new(discard_error),
                }),
            };
        }
    };

    match staged.commit() {
        Ok(ProjectTaskFilesRenameCommit::Complete) => Ok(renamed),
        Ok(ProjectTaskFilesRenameCommit::BackupRetained { path, source }) => {
            Err(RenameProjectError::BackupRetained { path, source })
        }
        Err(commit_error) => {
            let rollback = project_store
                .rename_project(
                    RenameProject {
                        current_id: renamed.id.clone(),
                        fields: project_fields(current),
                    },
                    &renamed,
                    home,
                )
                .await;
            match rollback {
                Ok(_) => Err(RenameProjectError::TaskFilesCommitRolledBack {
                    commit_error: anyhow::Error::new(commit_error),
                }),
                Err(rollback_error) => Err(RenameProjectError::TaskFilesCommitRollbackFailed {
                    commit_error: anyhow::Error::new(commit_error),
                    rollback_error: Box::new(rollback_error),
                }),
            }
        }
    }
}

async fn reject_external_dependents(
    project_id: &ProjectId,
    projects: &impl ProjectStore,
    tasks: &impl TaskVault,
) -> Result<(), RenameProjectError> {
    let projects = projects
        .list_projects(ProjectStatusFilter::IncludingPaused)
        .await
        .map_err(|source| RenameProjectError::Unexpected {
            context: "listing projects for dependency checks",
            source: anyhow::Error::new(source),
        })?;
    let mut dependents = Vec::new();
    for project in projects.iter().filter(|project| &project.id != project_id) {
        let records = tasks.list_task_dependencies(project).map_err(|source| {
            RenameProjectError::Unexpected {
                context: "reading external task dependencies",
                source: anyhow::Error::new(source),
            }
        })?;
        for (id, record) in records {
            match record.blocked_by {
                StoredBlockedBy::Valid(blockers)
                    if blockers.iter().any(|id| id.project_id() == project_id) =>
                {
                    dependents.push(id);
                }
                StoredBlockedBy::Malformed { .. } => {
                    return Err(RenameProjectError::MalformedDependencies { task: id });
                }
                StoredBlockedBy::Absent | StoredBlockedBy::Valid(_) => {}
            }
        }
    }
    if dependents.is_empty() {
        return Ok(());
    }
    dependents.sort_unstable();
    Err(RenameProjectError::ExternalDependents {
        project_id: project_id.clone(),
        dependents,
    })
}

/// Compares resolved paths lexically, so each project owns the subtree below its directory.
async fn reject_destination_inside_other_project(
    project_id: &ProjectId,
    destination: &std::path::Path,
    projects: &impl ProjectStore,
    home: &HomeDirectory,
) -> Result<(), RenameProjectError> {
    let projects = projects
        .list_projects(ProjectStatusFilter::IncludingPaused)
        .await
        .map_err(|source| RenameProjectError::Unexpected {
            context: "listing projects for task directory checks",
            source: anyhow::Error::new(source),
        })?;
    for project in projects.iter().filter(|project| &project.id != project_id) {
        let tasks = resolve_tasks_path(&project.id, &project.tasks, home)?;
        // Equal paths are reported by the registry as a task-location collision.
        if destination != tasks && destination.starts_with(&tasks) {
            return Err(RenameProjectError::DestinationInsideProject {
                path: destination.to_path_buf(),
                project: project.id.clone(),
            });
        }
    }
    Ok(())
}

fn get_project_error(error: GetProjectError) -> RenameProjectError {
    match error {
        GetProjectError::ProjectNotFound { id } => RenameProjectError::SourceProjectNotFound { id },
        GetProjectError::Unexpected { context, source } => {
            RenameProjectError::Unexpected { context, source }
        }
    }
}

fn resolve_tasks_path(
    project_id: &ProjectId,
    tasks: &ProjectTasks,
    home: &HomeDirectory,
) -> Result<PathBuf, RenameProjectError> {
    runtime_path::resolve(tasks.path().as_ref(), home)
        .map(|resolved| resolved.path().to_path_buf())
        .map_err(|source| {
            TaskLocationError::InvalidPath {
                project_id: project_id.clone(),
                path: tasks.path().clone(),
                source,
            }
            .into()
        })
}

fn project_fields(project: Project) -> ProjectFields {
    ProjectFields {
        id: project.id,
        title: project.title,
        source: project.source,
        tasks: project.tasks,
        obsidian_vault: project.obsidian_vault,
        snapshot_enabled: project.snapshot_enabled,
    }
}
