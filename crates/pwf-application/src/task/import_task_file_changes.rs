use std::collections::{BTreeMap, BTreeSet};

use pwf_models::{
    project::{Project, ProjectId},
    task::TaskId,
};
use pwf_wire::change::{NewTaskChange, TaskChange, TaskChangeKind, TaskChangeOrigin};

use crate::ports::{
    task_change_log::{TaskChangeLog, TaskChangeLogError},
    task_file_observer::{ObservedTaskFile, ObservedTaskFiles, TaskFileObserver},
};

const STARTUP_HISTORY_BATCH_SIZE: usize = 128;

#[derive(Debug, thiserror::Error)]
pub enum ImportTaskFileChangesError {
    #[error("cannot read task files for project {project}: {source}")]
    Observe {
        project: ProjectId,
        #[source]
        source: anyhow::Error,
    },
    #[error("{source}")]
    Log {
        #[source]
        source: TaskChangeLogError,
        /// Changes committed before the failure still need to reach live consumers.
        committed_changes: Vec<TaskChange>,
    },
}

pub struct ImportTaskFileChanges<'a> {
    pub project: &'a Project,
    /// The files the previous import observed; `None` compares only with the change log, so
    /// tasks without logged changes become the baseline silently.
    pub previous: Option<&'a ObservedTaskFiles>,
}

#[derive(Debug)]
pub struct ImportedTaskFileChanges {
    /// The baseline for the next import.
    pub observed: ObservedTaskFiles,
    pub changes: Vec<TaskChange>,
}

/// Records task-file edits that the change log does not already reflect, such as edits made in
/// an editor. The caller serializes this with server mutations so that their own writes are
/// already logged when the files are compared.
#[cqrsy::command]
pub async fn execute(
    command: ImportTaskFileChanges<'_>,
    task_files: &impl TaskFileObserver,
    log: &impl TaskChangeLog,
) -> Result<ImportedTaskFileChanges, ImportTaskFileChangesError> {
    let mut observed = task_files
        .observe_task_files(command.project)
        .map_err(|source| ImportTaskFileChangesError::Observe {
            project: command.project.id.clone(),
            source: anyhow::Error::new(source),
        })?;
    let candidates = candidates(command.previous, &observed);
    let batched = command.previous.is_none() && candidates.len() > 1;
    let mut latest_batch = BTreeMap::new();
    let mut batch_end = 0;
    let mut changes = Vec::new();
    for (offset, candidate) in candidates.iter().enumerate() {
        if batched && offset >= batch_end {
            let ids = candidates[offset..]
                .iter()
                .take(STARTUP_HISTORY_BATCH_SIZE)
                .map(|candidate| candidate.id.clone())
                .collect::<BTreeSet<_>>();
            batch_end = offset + ids.len();
            latest_batch = log.latest_changes(&ids).await.map_err(|source| {
                ImportTaskFileChangesError::Log {
                    source,
                    committed_changes: std::mem::take(&mut changes),
                }
            })?;
        }
        let latest = if batched {
            Ok(latest_batch.remove(candidate.id))
        } else {
            log.latest_change(candidate.id).await
        }
        .map_err(|source| ImportTaskFileChangesError::Log {
            source,
            committed_changes: std::mem::take(&mut changes),
        })?;
        if let Some(change) = candidate.change(latest.as_ref()) {
            let change = log.record(change, None).await.map_err(|source| {
                ImportTaskFileChangesError::Log {
                    source,
                    committed_changes: std::mem::take(&mut changes),
                }
            })?;
            changes.push(change);
            // Appending can prune history a later candidate needs, so the next one rereads.
            batch_end = offset + 1;
        }
    }
    if !observed.complete
        && let Some(previous) = command.previous
    {
        for (id, file) in &previous.files {
            observed
                .files
                .entry(id.clone())
                .or_insert_with(|| file.clone());
        }
    }
    Ok(ImportedTaskFileChanges { observed, changes })
}

#[derive(Clone, Copy)]
enum Before<'a> {
    Unknown,
    Absent,
    Present(&'a ObservedTaskFile),
}

struct Candidate<'a> {
    id: &'a TaskId,
    before: Before<'a>,
    after: Option<&'a ObservedTaskFile>,
}

fn candidates<'a>(
    previous: Option<&'a ObservedTaskFiles>,
    observed: &'a ObservedTaskFiles,
) -> Vec<Candidate<'a>> {
    let Some(previous) = previous else {
        return observed
            .files
            .iter()
            .map(|(id, file)| Candidate {
                id,
                before: Before::Unknown,
                after: Some(file),
            })
            .collect();
    };
    let mut candidates: Vec<_> = observed
        .files
        .iter()
        .filter_map(|(id, file)| {
            let before = previous.files.get(id);
            (before != Some(file)).then_some(Candidate {
                id,
                before: before.map_or(Before::Absent, Before::Present),
                after: Some(file),
            })
        })
        .collect();
    if observed.complete {
        candidates.extend(
            previous
                .files
                .iter()
                .filter(|(id, _)| !observed.files.contains_key(*id))
                .map(|(id, file)| Candidate {
                    id,
                    before: Before::Present(file),
                    after: None,
                }),
        );
    }
    candidates
}

impl Candidate<'_> {
    /// Skips states the log already records, including the server's own writes.
    fn change(&self, latest: Option<&TaskChange>) -> Option<NewTaskChange> {
        let latest_deleted = latest.is_some_and(|change| change.kind == TaskChangeKind::Deleted);
        let Some(after) = self.after else {
            if latest_deleted {
                return None;
            }
            let status = match self.before {
                Before::Present(file) => file.status,
                Before::Unknown | Before::Absent => None,
            };
            return Some(self.file_change(TaskChangeKind::Deleted, status, None));
        };
        if latest.is_some_and(|change| {
            !latest_deleted && change.revision.as_ref() == Some(&after.revision)
        }) {
            return None;
        }
        // The log outranks the observation: a server write the watcher has not observed yet
        // still makes a later edit of that task an update.
        let kind = match (self.before, latest) {
            (_, Some(_)) if latest_deleted => TaskChangeKind::Created,
            (_, Some(_)) | (Before::Present(_), None) => TaskChangeKind::Updated,
            (Before::Absent, None) => TaskChangeKind::Created,
            (Before::Unknown, None) => return None,
        };
        Some(self.file_change(kind, after.status, Some(after.revision.clone())))
    }

    fn file_change(
        &self,
        kind: TaskChangeKind,
        status: Option<pwf_models::task::TaskStatus>,
        revision: Option<pwf_models::revision::ContentRevision>,
    ) -> NewTaskChange {
        NewTaskChange {
            task_id: self.id.clone(),
            kind,
            status,
            revision,
            origin: TaskChangeOrigin::File,
        }
    }
}
