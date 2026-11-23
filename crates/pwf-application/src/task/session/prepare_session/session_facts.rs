//! Reads everything a session's plan depends on: tasks, blockers, claims, and where it starts.

use std::{
    collections::BTreeSet,
    ffi::OsStr,
    path::{Path, PathBuf},
};

use pwf_models::{
    project::{HomeDirectory, Project, ProjectId, ProjectSourceValue},
    session::{SessionBranch, SessionSnippetId, SessionTaskIds, SessionWorkingDirectory},
    settings::WorktreeSettings,
    task::{TaskBody, TaskId, TaskStatus},
};
use pwf_wire::task::{
    BlockedByIssue, BlockedByResolution, BlockedByStatus, StoredBlockedBy, TaskHeading, TaskRecord,
    session::{PlanSession, PlannedWorktree, SessionWarning},
};

use super::{PrepareSessionError, SessionPlanningClients, SessionProjectPathError};
use crate::{
    ports::{
        project_directory::ProjectDirectoryClient, project_store::ProjectStore,
        project_worktree::ProjectWorktreeClient, task_vault::TaskVault,
        user_settings::UserSettingsReader,
    },
    project::{get_project::GetProjectError, get_projects, runtime_path},
    task::{blocked_by, resolve_task_project, task_claims::TaskClaims, task_projection},
};

pub(super) struct SessionFacts {
    pub(super) project: Project,
    pub(super) first_task: LaunchableTask,
    pub(super) other_tasks: Vec<LaunchableTask>,
    pub(super) warnings: Vec<SessionWarning>,
    pub(super) working_directory: SessionWorkingDirectory,
    pub(super) worktree: Option<PlannedWorktree>,
}

/// An active task whose metadata and body were validated for launching.
pub(super) struct LaunchableTask {
    pub(super) record: TaskRecord,
    pub(super) heading: TaskHeading,
}

pub(super) async fn gather(
    command: &PlanSession,
    worktree_settings: &WorktreeSettings,
    store: &impl TaskVault,
    project_store: &impl ProjectStore,
    home: &HomeDirectory,
    clients: &SessionPlanningClients<
        impl ProjectDirectoryClient,
        impl UserSettingsReader,
        impl ProjectWorktreeClient,
    >,
) -> Result<SessionFacts, PrepareSessionError> {
    let task_ids = &command.task_ids;
    let project = resolve_task_project::execute(task_ids.first().clone(), project_store).await?;
    let first_task = read_launchable_task(task_ids.first(), &project, store)?;
    let other_tasks = task_ids
        .iter()
        .skip(1)
        .map(|task_id| read_launchable_task(task_id, &project, store))
        .collect::<Result<Vec<_>, _>>()?;
    let mut warnings = blocker_warnings(
        std::iter::once(&first_task)
            .chain(&other_tasks)
            .map(|task| &task.record),
        task_ids,
        store,
        project_store,
    )
    .await;
    warnings.extend(claim_warnings(task_ids, &clients.claims));
    let (working_directory, worktree) = plan_launch_directory(
        command,
        &project,
        home,
        worktree_settings,
        &clients.project_directory,
        &clients.worktrees,
    )
    .await?;
    Ok(SessionFacts {
        project,
        first_task,
        other_tasks,
        warnings,
        working_directory,
        worktree,
    })
}

fn read_launchable_task(
    task_id: &TaskId,
    project: &Project,
    store: &impl TaskVault,
) -> Result<LaunchableTask, PrepareSessionError> {
    let record = store
        .get_task_record(project, task_id)
        .map_err(|source| PrepareSessionError::ReadTask {
            id: task_id.clone(),
            source: anyhow::Error::new(source),
        })?
        .ok_or_else(|| PrepareSessionError::TaskNotFound {
            id: task_id.clone(),
        })?;
    if record.status != TaskStatus::Active {
        return Err(PrepareSessionError::TaskNotActive {
            id: record.id,
            status: record.status,
        });
    }
    let invalid_metadata =
        |error| PrepareSessionError::InvalidTaskMetadata(anyhow::Error::new(error));
    let heading =
        task_projection::task_heading(&record.id, &record.title).map_err(invalid_metadata)?;
    task_projection::task_effort(&record.id, record.effort.as_deref()).map_err(invalid_metadata)?;
    task_projection::task_priority(&record.id, record.priority.as_deref())
        .map_err(invalid_metadata)?;
    let launch = task_projection::derive_flags(&TaskBody::new(record.body.trim()));
    if !launch.is_ready() {
        return Err(PrepareSessionError::NotLaunchable {
            id: task_id.clone(),
            launch,
        });
    }
    Ok(LaunchableTask { record, heading })
}

/// Reads the projects that all the selected tasks' blockers reference once, then reports each
/// task's blockers in order.
async fn blocker_warnings(
    records: impl Iterator<Item = &TaskRecord> + Clone,
    task_ids: &SessionTaskIds,
    store: &impl TaskVault,
    project_store: &impl ProjectStore,
) -> Vec<SessionWarning> {
    let project_ids = records
        .clone()
        .filter_map(|record| match &record.blocked_by {
            StoredBlockedBy::Valid(blocked_by) => Some(blocked_by),
            StoredBlockedBy::Absent | StoredBlockedBy::Malformed { .. } => None,
        })
        .flat_map(|blocked_by| blocked_by.iter().map(|id| id.project_id().clone()))
        .collect::<BTreeSet<ProjectId>>();
    let projects = if project_ids.is_empty() {
        Ok(Vec::new())
    } else {
        get_projects::execute(&project_ids, project_store).await
    };
    records
        .flat_map(|record| record_blocker_warnings(record, task_ids, &projects, store))
        .collect()
}

fn record_blocker_warnings(
    record: &TaskRecord,
    task_ids: &SessionTaskIds,
    projects: &Result<Vec<Project>, GetProjectError>,
    store: &impl TaskVault,
) -> Vec<SessionWarning> {
    let blocked_by = match &record.blocked_by {
        StoredBlockedBy::Absent => return Vec::new(),
        StoredBlockedBy::Malformed { raw, reason } => {
            return vec![SessionWarning::BlockedByMetadata(
                BlockedByIssue::Malformed {
                    path: record.locator.clone(),
                    raw: raw.clone(),
                    reason: reason.clone(),
                },
            )];
        }
        StoredBlockedBy::Valid(blocked_by) => blocked_by,
    };
    let statuses = match projects {
        Ok(projects) => blocked_by::statuses(blocked_by, store, None, projects),
        Err(error) => blocked_by
            .iter()
            .map(|id| BlockedByStatus {
                id: id.clone(),
                title: None,
                resolution: BlockedByResolution::Unavailable {
                    reason: error.to_string(),
                },
            })
            .collect(),
    };
    blocker_status_warnings(statuses, task_ids)
}

/// Warns for unresolved blockers outside the session: a blocker among the session's own tasks is
/// work the session itself does.
fn blocker_status_warnings(
    statuses: Vec<BlockedByStatus>,
    task_ids: &SessionTaskIds,
) -> Vec<SessionWarning> {
    statuses
        .into_iter()
        .filter(|status| status.resolution.is_warning())
        .filter(|status| !task_ids.iter().any(|task_id| *task_id == status.id))
        .map(SessionWarning::BlockedBy)
        .collect()
}

fn claim_warnings(task_ids: &SessionTaskIds, claims: &TaskClaims) -> Vec<SessionWarning> {
    task_ids
        .iter()
        .filter_map(|task_id| claims.get(task_id))
        .map(SessionWarning::Claimed)
        .collect()
}

fn resolve_project_path(
    source_value: &ProjectSourceValue,
    project_id: &ProjectId,
    home: &HomeDirectory,
) -> Result<SessionWorkingDirectory, PrepareSessionError> {
    let invalid_path = |source: SessionProjectPathError| PrepareSessionError::InvalidProjectPath {
        project_id: project_id.clone(),
        source,
    };
    let resolved = runtime_path::resolve(source_value.as_ref(), home)
        .map_err(|source| invalid_path(source.into()))?;
    SessionWorkingDirectory::try_from_path(resolved.path())
        .map_err(|source| invalid_path(source.into()))
}

/// Resolves where the agent starts: the project source, or the matching directory inside a
/// worktree beside the source's checkout.
async fn plan_launch_directory(
    command: &PlanSession,
    project: &Project,
    home: &HomeDirectory,
    settings: &WorktreeSettings,
    project_directory: &impl ProjectDirectoryClient,
    worktrees: &impl ProjectWorktreeClient,
) -> Result<(SessionWorkingDirectory, Option<PlannedWorktree>), PrepareSessionError> {
    let source =
        project
            .source
            .as_ref()
            .ok_or_else(|| PrepareSessionError::ProjectSourceMissing {
                project_id: project.id.clone(),
            })?;
    let source = resolve_project_path(source.value(), &project.id, home)?;
    if !project_directory.is_directory(source.as_path()) {
        return Err(PrepareSessionError::ProjectPathMissing {
            project_id: project.id.clone(),
            path: source,
        });
    }
    if !command
        .snippet_ids
        .iter()
        .any(SessionSnippetId::is_worktree)
    {
        return Ok((source, None));
    }
    let worktree_error = |source: anyhow::Error| PrepareSessionError::Worktree {
        project_id: project.id.clone(),
        source,
    };
    let source_path = project_directory
        .canonicalize(source.as_path())
        .map_err(|error| worktree_error(error.into()))?;
    let checkout = worktrees
        .checkout_root(&source_path)
        .await
        .map_err(|error| worktree_error(error.into()))?;
    let checkout = project_directory
        .canonicalize(&checkout)
        .map_err(|error| worktree_error(error.into()))?;
    let branch = command.task_ids.branch();
    let checkout_name = checkout
        .file_name()
        .ok_or_else(|| worktree_error(anyhow::anyhow!("the checkout has no directory name")))?;
    let path = worktree_path(project_directory, &checkout, checkout_name, &branch);
    let nested = source_path.strip_prefix(&checkout).map_err(|_| {
        worktree_error(anyhow::anyhow!(
            "the project source {} is outside its checkout {}",
            source_path.display(),
            checkout.display()
        ))
    })?;
    let working_directory = if nested.as_os_str().is_empty() {
        SessionWorkingDirectory::try_from_path(&path)
    } else {
        SessionWorkingDirectory::try_from_path(&path.join(nested))
    }
    .map_err(|error| worktree_error(anyhow::anyhow!("the worktree path: {error}")))?;
    let worktree = PlannedWorktree {
        exists: project_directory.is_directory(&path),
        checkout,
        path,
        branch,
        setup: settings.setup_for(&project.id).cloned(),
    };
    Ok((working_directory, Some(worktree)))
}

/// Plans `<checkout-parent>/<checkout-name>.<branch>`, at the checkout's own depth so relative
/// paths to the checkout's siblings resolve the same from the worktree. A worktree already at the
/// earlier `<checkout-name>.worktrees/<branch>` layout is reused instead, because Git refuses to
/// check its branch out a second time.
fn worktree_path(
    project_directory: &impl ProjectDirectoryClient,
    checkout: &Path,
    checkout_name: &OsStr,
    branch: &SessionBranch,
) -> PathBuf {
    let mut flat_name = checkout_name.to_os_string();
    flat_name.push(".");
    flat_name.push(branch.as_ref());
    let flat = checkout.with_file_name(flat_name);
    let mut container_name = checkout_name.to_os_string();
    container_name.push(".worktrees");
    let nested = checkout
        .with_file_name(container_name)
        .join(Path::new(branch.as_ref()));
    if !project_directory.is_directory(&flat) && project_directory.is_directory(&nested) {
        nested
    } else {
        flat
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    #[cfg(unix)]
    use std::{ffi::OsString, os::unix::ffi::OsStringExt};

    use pwf_models::{
        project::{HomeDirectory, ProjectId, ProjectSourceValue},
        session::SessionTaskIds,
        task::{TaskId, TaskStatus},
    };
    use pwf_wire::task::{BlockedByResolution, BlockedByStatus, session::SessionWarning};

    use super::{
        PrepareSessionError, SessionProjectPathError, blocker_status_warnings, resolve_project_path,
    };

    fn active_blocker(id: &str) -> BlockedByStatus {
        BlockedByStatus {
            id: TaskId::try_new(id).unwrap(),
            title: None,
            resolution: BlockedByResolution::Found(TaskStatus::Active),
        }
    }

    #[test]
    fn blocker_warnings_skip_blockers_the_session_carries_and_keep_outside_ones() {
        let task_ids = SessionTaskIds::try_new(
            ["MUX-0559", "MUX-0562"].map(|id| TaskId::try_new(id).unwrap()),
        )
        .unwrap();
        let outside = active_blocker("MUX-0001");

        let warnings =
            blocker_status_warnings(vec![active_blocker("MUX-0562"), outside.clone()], &task_ids);

        assert_eq!(warnings, [SessionWarning::BlockedBy(outside)]);
    }

    #[cfg(unix)]
    #[test]
    fn non_unicode_runtime_project_path_is_rejected_before_session_planning() {
        let home = HomeDirectory::new(PathBuf::from(OsString::from_vec(vec![
            b'/', b'h', b'o', b'm', b'e', b'/', 0xff,
        ])));
        let source = ProjectSourceValue::try_new("~").unwrap();
        let project_id = ProjectId::try_new("FOO").unwrap();

        let error = resolve_project_path(&source, &project_id, &home).unwrap_err();

        assert!(matches!(
            error,
            PrepareSessionError::InvalidProjectPath { .. }
        ));
        assert!(error.to_string().contains("not valid Unicode"));
    }

    #[test]
    fn invalid_runtime_project_path_retains_the_resolution_error() {
        let home = HomeDirectory::new(PathBuf::from("/home/dev"));
        let source = ProjectSourceValue::try_new("~/../foo").unwrap();
        let project_id = ProjectId::try_new("FOO").unwrap();

        let error = resolve_project_path(&source, &project_id, &home).unwrap_err();

        assert!(matches!(
            error,
            PrepareSessionError::InvalidProjectPath {
                source: SessionProjectPathError::Runtime(_),
                ..
            }
        ));
    }
}
