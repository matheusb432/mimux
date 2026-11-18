//! Resolves conflict copies that a file synchronizer left in a task directory when two boxes
//! wrote the same task file while apart. A copy holding a different task, such as one both boxes
//! created under the same ID, moves to a fresh ID; a copy that another task file already holds
//! is removed; a copy of the same task edited on both boxes stays for the user to merge.

use std::collections::BTreeSet;

use pwf_models::{project::Project, task::TaskId};
use pwf_wire::task::TaskFilePath;

use super::reserve_task_id;
use crate::ports::{
    project_store::ProjectStore,
    task_conflict_copies::{TaskConflictCopies, TaskConflictCopy},
    task_vault::TaskVault,
};

#[derive(Debug, thiserror::Error)]
#[error("cannot list conflict copies of {project}'s tasks: {source}")]
pub struct ResolveTaskConflictCopiesError {
    project: pwf_models::project::ProjectId,
    #[source]
    source: anyhow::Error,
}

#[derive(Debug, Clone, Copy)]
pub struct ResolveTaskConflictCopies<'request> {
    pub project: &'request Project,
    /// Copies this box may change now; `None` permits every copy. Boxes other than the fleet's
    /// conflict resolver act only on copies the resolver left alone for a while.
    pub permitted: Option<&'request BTreeSet<TaskFilePath>>,
}

/// Why a copy stays for the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeptReason {
    /// Both boxes edited the same task; merge the copy's edits by hand.
    SameTaskEdited,
    /// No task file holds the copy's ID any more.
    OriginalMissing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenumberedTask {
    pub copy: TaskFilePath,
    pub from: TaskId,
    pub to: TaskId,
    pub task: TaskFilePath,
    pub sidecars: Vec<TaskFilePath>,
}

#[derive(Debug, Default)]
pub struct ResolvedTaskConflictCopies {
    pub renumbered: Vec<RenumberedTask>,
    pub removed: Vec<TaskFilePath>,
    pub kept: Vec<(TaskFilePath, KeptReason)>,
    /// Copies this box is not yet permitted to change.
    pub waiting: Vec<TaskFilePath>,
    pub failed: Vec<(TaskFilePath, anyhow::Error)>,
}

enum Action {
    Renumber,
    Remove,
    Keep(KeptReason),
}

fn decide(copy: &TaskConflictCopy) -> Action {
    if copy.renumbered_as.is_some() {
        return Action::Remove;
    }
    match &copy.original {
        None => Action::Keep(KeptReason::OriginalMissing),
        Some(original) if original.identical => Action::Remove,
        Some(original) if original.identity.matches(&copy.identity) => {
            Action::Keep(KeptReason::SameTaskEdited)
        }
        Some(_) => Action::Renumber,
    }
}

#[cqrsy::command]
pub async fn execute<S>(
    request: ResolveTaskConflictCopies<'_>,
    store: &S,
    projects: &impl ProjectStore,
) -> Result<ResolvedTaskConflictCopies, ResolveTaskConflictCopiesError>
where
    S: TaskConflictCopies + TaskVault,
{
    let project = request.project;
    let copies = store.list_task_conflict_copies(project).map_err(|source| {
        ResolveTaskConflictCopiesError {
            project: project.id.clone(),
            source: source.into(),
        }
    })?;
    let mut resolved = ResolvedTaskConflictCopies::default();
    for copy in copies {
        let action = decide(&copy);
        if let Action::Keep(reason) = action {
            resolved.kept.push((copy.locator, reason));
            continue;
        }
        if request
            .permitted
            .is_some_and(|permitted| !permitted.contains(&copy.locator))
        {
            resolved.waiting.push(copy.locator);
            continue;
        }
        let result = match action {
            Action::Remove => store
                .remove_task_conflict_copy(project, &copy)
                .map(|()| resolved.removed.push(copy.locator.clone()))
                .map_err(Into::into),
            Action::Renumber => renumber(project, &copy, store, projects)
                .await
                .map(|renumbered| resolved.renumbered.push(renumbered)),
            Action::Keep(_) => Ok(()),
        };
        if let Err(error) = result {
            resolved.failed.push((copy.locator, error));
        }
    }
    Ok(resolved)
}

async fn renumber<S>(
    project: &Project,
    copy: &TaskConflictCopy,
    store: &S,
    projects: &impl ProjectStore,
) -> anyhow::Result<RenumberedTask>
where
    S: TaskConflictCopies + TaskVault,
{
    let id = reserve_task_id::execute(project, store, projects).await?;
    let renumbered = store.renumber_task_conflict_copy(project, copy, &id)?;
    Ok(RenumberedTask {
        copy: copy.locator.clone(),
        from: copy.id.clone(),
        to: id,
        task: renumbered.task,
        sidecars: renumbered.sidecars,
    })
}

#[cfg(test)]
mod tests {
    use pwf_models::revision::ContentRevision;

    use super::*;
    use crate::ports::task_conflict_copies::{ConflictedTask, TaskIdentity};

    fn identity(created_at: Option<&str>, title: &str) -> TaskIdentity {
        TaskIdentity {
            created_at: created_at.map(Into::into),
            title: Some(title.into()),
        }
    }

    fn copy(identity: TaskIdentity, original: Option<ConflictedTask>) -> TaskConflictCopy {
        TaskConflictCopy {
            locator: TaskFilePath::new(
                "/tasks/FOO-0001.sync-conflict-20261024-153012-ABCDEF7.md".into(),
            ),
            id: "FOO-0001".parse().unwrap(),
            revision: ContentRevision::try_new("0".repeat(64)).unwrap(),
            identity,
            original,
            renumbered_as: None,
        }
    }

    fn original(identity: TaskIdentity, identical: bool) -> ConflictedTask {
        ConflictedTask {
            identity,
            identical,
        }
    }

    #[test]
    fn copies_of_other_tasks_move_and_edits_of_the_same_task_stay() {
        let created = Some("2026-10-24T10:00:00-03:00");
        let later = Some("2026-10-24T10:05:00-03:00");
        assert!(matches!(
            decide(&copy(
                identity(later, "Other"),
                Some(original(identity(created, "Task"), false))
            )),
            Action::Renumber
        ));
        assert!(matches!(
            decide(&copy(
                identity(created, "Renamed on one box"),
                Some(original(identity(created, "Task"), false))
            )),
            Action::Keep(KeptReason::SameTaskEdited)
        ));
        assert!(matches!(
            decide(&copy(
                identity(None, "Other"),
                Some(original(identity(created, "Task"), false))
            )),
            Action::Renumber
        ));
        assert!(matches!(
            decide(&copy(
                identity(None, "Task"),
                Some(original(identity(None, "Task"), false))
            )),
            Action::Keep(KeptReason::SameTaskEdited)
        ));
        assert!(matches!(
            decide(&copy(identity(created, "Task"), None)),
            Action::Keep(KeptReason::OriginalMissing)
        ));
        assert!(matches!(
            decide(&copy(
                identity(created, "Task"),
                Some(original(identity(created, "Task"), true))
            )),
            Action::Remove
        ));
        let mut already_moved = copy(
            identity(later, "Other"),
            Some(original(identity(created, "Task"), false)),
        );
        already_moved.renumbered_as = Some("FOO-0002".parse().unwrap());
        assert!(matches!(decide(&already_moved), Action::Remove));
    }
}
