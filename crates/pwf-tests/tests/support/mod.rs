use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::{Arc, Mutex, MutexGuard},
};

use pwf_application::{
    ports::{
        clock::Clock,
        project_directory::ProjectDirectoryClient,
        project_note::{
            DeleteProjectNoteError, NewProjectNote, ProjectNotePatch, ProjectNoteRecord,
            ProjectNotes,
        },
        task_vault::{
            NullablePatch, TaskDependencyRecord, TaskGraphRecord, TaskGraphSnapshot, TaskInsertion,
            TaskMutationError, TaskPatch, TaskRevisionState, TaskVault, TaskWrite, TaskWriteSet,
        },
        user_settings::{TaskBodyPresetReader, UserSettingsLoadError},
    },
    task::body_presets::{
        MarkerSectionDefinition, MarkerSectionHeadingLevel, MarkerSectionItemStyle, TaskBodyPreset,
        TaskBodyPresets,
    },
};
use pwf_models::{
    AppDate,
    note::{NoteId, NoteTitle, ProjectNote},
    project::{
        Project, ProjectId, ProjectName, ProjectSource, ProjectSourceKind, ProjectSourceValue,
        ProjectTasks, ProjectTasksKind, ProjectTasksPath,
    },
    revision::ContentRevision,
    task::{TaskId, TaskStatus, TaskTags, TaskTimestamp},
};
use pwf_wire::task::{RawTaskTags, StoredBlockedBy, TaskRecord};

mod database;

/// A project store over the test catalogue kept in `pool`, resolving `~/` against
/// `/home/tester`.
pub(crate) fn project_store(
    pool: &sqlx::SqlitePool,
) -> pwf_infra::project_store::SqliteProjectStore {
    pwf_infra::project_store::SqliteProjectStore::with_test_catalogue(
        pool.clone(),
        pwf_models::project::HomeDirectory::new("/home/tester".into()),
    )
}

pub(crate) use database::{
    copy_migrated_database, insert_project, insert_unrelated_invalid_project, migrated_database,
};
pub(crate) use pwf_application::testing::{
    blocked_by, stored_blocked_by, task_record, task_timestamp,
};

/// Serves one fixed task-body preset snapshot.
#[derive(Clone)]
pub(crate) struct FixedTaskBodyPresets(TaskBodyPresets);

impl Default for FixedTaskBodyPresets {
    fn default() -> Self {
        Self(TaskBodyPresets::try_new(Vec::new(), None, Vec::new()).unwrap())
    }
}

impl FixedTaskBodyPresets {
    /// Selects one user preset built from `(marker, header, heading level, item style)` rows.
    pub(crate) fn selecting(sections: &[(&str, &str, u8, MarkerSectionItemStyle)]) -> Self {
        Self(
            TaskBodyPresets::try_new(vec![custom_preset(sections)], Some("custom"), Vec::new())
                .unwrap(),
        )
    }

    /// Selects one user preset only for `project_id`, keeping the built-in global default.
    pub(crate) fn for_project(
        project_id: &str,
        sections: &[(&str, &str, u8, MarkerSectionItemStyle)],
    ) -> Self {
        Self(
            TaskBodyPresets::try_new(
                vec![custom_preset(sections)],
                None,
                vec![(
                    ProjectId::try_new(project_id).unwrap(),
                    "custom".to_string(),
                )],
            )
            .unwrap(),
        )
    }
}

fn custom_preset(sections: &[(&str, &str, u8, MarkerSectionItemStyle)]) -> TaskBodyPreset {
    TaskBodyPreset::try_new(
        "custom",
        sections
            .iter()
            .map(|(marker, header, heading_level, item_style)| {
                MarkerSectionDefinition::try_new(
                    *marker,
                    *header,
                    MarkerSectionHeadingLevel::try_new(*heading_level).unwrap(),
                    *item_style,
                )
                .unwrap()
            })
            .collect(),
    )
    .unwrap()
}

impl TaskBodyPresetReader for FixedTaskBodyPresets {
    fn load_task_body_presets(&self) -> Result<TaskBodyPresets, UserSettingsLoadError> {
        Ok(self.0.clone())
    }
}

pub(crate) fn project_note(number: u32, title: impl AsRef<str>) -> ProjectNote {
    ProjectNote {
        id: NoteId::try_new(format!("FOO-NOTE-{number:04}")).unwrap(),
        title: NoteTitle::try_new(title.as_ref()).unwrap(),
        verified: None,
    }
}

#[derive(Clone)]
pub(crate) struct FixedClock;

impl Clock for FixedClock {
    fn now(&self) -> Result<TaskTimestamp, pwf_models::task::TaskTimestampError> {
        "2026-07-26T09:34:56-03:00".parse()
    }
}

#[derive(Debug, Default)]
struct InMemoryState {
    tasks: BTreeMap<ProjectName, Vec<TaskRecord>>,
    project_ids: BTreeMap<ProjectName, ProjectId>,
    project_notes: BTreeMap<ProjectName, Vec<ProjectNote>>,
    project_note_revisions: BTreeMap<NoteId, ContentRevision>,
    project_note_creations: BTreeMap<ProjectName, Vec<AppDate>>,
    project_note_patches: BTreeMap<ProjectName, Vec<ProjectNotePatch>>,
    failures: Vec<InMemoryStoreFailure>,
    next_task_revision: u64,
    dependency_reads: Vec<ProjectId>,
    graph_reads: Vec<ProjectId>,
    graph_failures: BTreeSet<ProjectId>,
    record_reads: Vec<TaskId>,
    record_read_results: BTreeMap<TaskId, Result<Option<TaskRecord>, InMemoryStoreError>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InMemoryStoreFailure {
    DeleteProjectNote,
    ListTasks,
    ListProjectNotes,
    ReadTask,
    ReadTaskRecord,
}

/// Provides thread-safe in-memory persistence for application tests.
///
/// Clones share one `Arc<Mutex<InMemoryState>>` and therefore observe the same writes.
#[derive(Debug, Clone, Default)]
pub struct InMemoryStore {
    state: Arc<Mutex<InMemoryState>>,
}

/// Reports rejected writes in the application test store.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum InMemoryStoreError {
    #[error("injected in-memory store failure: {operation}")]
    Injected { operation: &'static str },
    #[error("task {id} already exists")]
    TaskAlreadyExists { id: TaskId },
    #[error("task {id} does not exist")]
    TaskNotFound { id: TaskId },
    #[error("Task id is ambiguous: {id}")]
    AmbiguousTaskId { id: TaskId },
}

impl InMemoryStore {
    pub fn with_project(self, project: &str, tasks: Vec<TaskRecord>) -> Self {
        self.lock().tasks.insert(project_name(project), tasks);
        self
    }

    /// Registers the project ID used by task insertion.
    pub fn with_project_id(self, project: &str, project_id: &str) -> Self {
        self.lock()
            .project_ids
            .insert(project_name(project), project_id.parse().unwrap());
        self
    }

    pub(crate) fn dependency_reads(&self) -> Vec<ProjectId> {
        self.lock().dependency_reads.clone()
    }

    pub(crate) fn graph_reads(&self) -> Vec<ProjectId> {
        self.lock().graph_reads.clone()
    }

    pub(crate) fn with_graph_failure(self, project: &str) -> Self {
        self.lock().graph_failures.insert(project.parse().unwrap());
        self
    }

    pub(crate) fn with_record_read(
        self,
        id: &str,
        result: Result<Option<TaskRecord>, InMemoryStoreError>,
    ) -> Self {
        self.lock()
            .record_read_results
            .insert(id.parse().unwrap(), result);
        self
    }

    pub(crate) fn record_reads(&self) -> Vec<TaskId> {
        self.lock().record_reads.clone()
    }

    pub fn tasks(&self, project: &str) -> Vec<TaskRecord> {
        self.lock()
            .tasks
            .get(&project_name(project))
            .cloned()
            .unwrap_or_default()
    }

    pub(crate) fn externally_edit_task(&self, project: &Project, id: &TaskId) {
        let mut state = self.lock();
        let revision = next_task_revision(&mut state);
        let record = state
            .tasks
            .entry(project.title.clone())
            .or_default()
            .iter_mut()
            .find(|task| task.id == *id)
            .unwrap();
        record.source.push_str("\nexternal edit\n");
        record.body.push_str("\nexternal edit\n");
        record.revision = revision;
    }

    pub fn with_project_notes(self, project: &str, notes: Vec<ProjectNote>) -> Self {
        let mut state = self.lock();
        for note in &notes {
            let revision = next_task_revision(&mut state);
            state
                .project_note_revisions
                .insert(note.id.clone(), revision);
        }
        state.project_notes.insert(project_name(project), notes);
        drop(state);
        self
    }

    pub fn project_notes(&self, project: &str) -> Vec<ProjectNote> {
        self.lock()
            .project_notes
            .get(&project_name(project))
            .cloned()
            .unwrap_or_default()
    }

    pub fn project_note_creations(&self, project: &str) -> Vec<AppDate> {
        self.lock()
            .project_note_creations
            .get(&project_name(project))
            .cloned()
            .unwrap_or_default()
    }

    pub fn project_note_patches(&self, project: &str) -> Vec<ProjectNotePatch> {
        self.lock()
            .project_note_patches
            .get(&project_name(project))
            .cloned()
            .unwrap_or_default()
    }

    pub(crate) fn with_failure(self, failure: InMemoryStoreFailure) -> Self {
        self.lock().failures.push(failure);
        self
    }

    fn lock(&self) -> MutexGuard<'_, InMemoryState> {
        self.state.lock().unwrap()
    }
}

fn project_name(project: &str) -> ProjectName {
    ProjectName::try_new(project).unwrap()
}

pub(crate) fn project(project_id: &str, title: &str) -> Project {
    Project {
        obsidian_vault: None,
        id: project_id.parse().unwrap(),
        title: project_name(title),
        source: Some(ProjectSource::new(
            ProjectSourceKind::Directory,
            ProjectSourceValue::try_new(format!("/work/{title}")).unwrap(),
        )),
        tasks: ProjectTasks::new(
            ProjectTasksKind::Directory,
            ProjectTasksPath::try_new(format!("/tasks/{title}")).unwrap(),
        ),
        created_at: "2026-07-25T00:00:00.000Z".parse().unwrap(),
        status: pwf_models::project::ProjectStatus::Active,
        snapshot_enabled: false,
        landing: pwf_models::project::ProjectLanding::Off,
    }
}

pub(crate) fn app_date(raw: impl AsRef<str>) -> AppDate {
    raw.as_ref().parse().unwrap()
}

pub(crate) const FOO_0001_SOURCE: &str = "---\nid: FOO-0001\nstatus: active\ntitle: do the thing\nproject: foo\ncreated_at: 2026-06-20T00:00:00Z\n---\n\n## Goals\n- do the thing\n";

pub(crate) fn staged_task() -> (InMemoryStore, Vec<Project>) {
    let record = TaskRecord {
        title: "do the thing".to_string(),
        created_at: Some(task_timestamp("2026-06-20T00:00:00Z")),
        body: "\n## Goals\n- do the thing\n".to_string(),
        source: FOO_0001_SOURCE.to_string(),
        locator: pwf_wire::task::TaskFilePath::new("/notes/foo/FOO-0001.md".into()),
        ..task_record("FOO-0001")
    };
    (
        InMemoryStore::default().with_project("foo", vec![record]),
        vec![project("FOO", "foo")],
    )
}

pub struct InMemoryGraphSnapshot {
    records: BTreeMap<TaskId, Result<Arc<TaskGraphRecord>, Arc<InMemoryStoreError>>>,
}

impl TaskGraphSnapshot for InMemoryGraphSnapshot {
    type Error = InMemoryStoreError;

    fn get(&self, id: &TaskId) -> Option<&Result<Arc<TaskGraphRecord>, Arc<Self::Error>>> {
        self.records.get(id)
    }

    fn iter(
        &self,
    ) -> impl Iterator<Item = (&TaskId, &Result<Arc<TaskGraphRecord>, Arc<Self::Error>>)> {
        self.records.iter()
    }
}

impl TaskVault for InMemoryStore {
    type Error = InMemoryStoreError;
    type GraphSnapshot = InMemoryGraphSnapshot;

    fn task_deletion(
        &self,
        project: &Project,
    ) -> Result<pwf_wire::confirmation::TaskDeletion, Self::Error> {
        Ok(project.obsidian_vault.as_ref().map_or(
            pwf_wire::confirmation::TaskDeletion::HardDelete,
            |vault| pwf_wire::confirmation::TaskDeletion::MoveToTrash {
                obsidian_vault: vault.as_ref().into(),
            },
        ))
    }

    fn get_task_record(
        &self,
        project: &Project,
        id: &TaskId,
    ) -> Result<Option<TaskRecord>, Self::Error> {
        let mut state = self.lock();
        state.record_reads.push(id.clone());
        if let Some(result) = state.record_read_results.get(id) {
            return result.clone();
        }
        if state.failures.iter().any(|failure| {
            matches!(
                failure,
                InMemoryStoreFailure::ReadTask | InMemoryStoreFailure::ReadTaskRecord
            )
        }) {
            return Err(InMemoryStoreError::Injected {
                operation: "task-read",
            });
        }
        let mut matches = state
            .tasks
            .get(&project.title)
            .into_iter()
            .flatten()
            .filter(|task| task.id == *id);
        let record = matches.next().cloned();
        if matches.next().is_some() {
            return Err(InMemoryStoreError::AmbiguousTaskId { id: id.clone() });
        }
        Ok(record)
    }

    fn list_task_dependencies(
        &self,
        project: &Project,
    ) -> Result<HashMap<TaskId, TaskDependencyRecord>, Self::Error> {
        let mut state = self.lock();
        state.dependency_reads.push(project.id.clone());
        if state.failures.contains(&InMemoryStoreFailure::ReadTask) {
            return Err(InMemoryStoreError::Injected {
                operation: "task-read",
            });
        }
        Ok(state
            .tasks
            .get(&project.title)
            .into_iter()
            .flatten()
            .map(|task| {
                (
                    task.id.clone(),
                    TaskDependencyRecord {
                        blocked_by: task.blocked_by.clone(),
                        locator: task.locator.clone(),
                    },
                )
            })
            .collect())
    }

    fn list_task_graph_records(
        &self,
        project: &Project,
    ) -> Result<Self::GraphSnapshot, Self::Error> {
        let mut state = self.lock();
        state.graph_reads.push(project.id.clone());
        if state.graph_failures.contains(&project.id) {
            return Err(InMemoryStoreError::Injected {
                operation: "graph-read",
            });
        }
        Ok(InMemoryGraphSnapshot {
            records: state
                .tasks
                .get(&project.title)
                .into_iter()
                .flatten()
                .map(|task| {
                    (
                        task.id.clone(),
                        Ok(Arc::new(TaskGraphRecord {
                            title: task.title.clone(),
                            status: task.status,
                            blocked_by: task.blocked_by.clone(),
                        })),
                    )
                })
                .collect(),
        })
    }

    fn list_tasks(&self, project: &Project) -> Result<Vec<TaskRecord>, Self::Error> {
        if self
            .lock()
            .failures
            .contains(&InMemoryStoreFailure::ListTasks)
        {
            return Err(InMemoryStoreError::Injected {
                operation: "task-list",
            });
        }
        Ok(self
            .lock()
            .tasks
            .get(&project.title)
            .cloned()
            .unwrap_or_default())
    }

    fn highest_task_id(&self, project: &Project) -> Result<Option<TaskId>, Self::Error> {
        Ok(self
            .lock()
            .tasks
            .get(&project.title)
            .into_iter()
            .flatten()
            .map(|task| task.id.clone())
            .max_by_key(TaskId::number))
    }

    fn highest_named_task_id(&self, project: &Project) -> Result<Option<TaskId>, Self::Error> {
        self.highest_task_id(project)
    }

    /// Materializes an active record at the exact prevalidated task ID.
    fn insert_task(&self, insertion: TaskInsertion<'_>) -> Result<(), Self::Error> {
        let (project, id, new) = insertion.into_parts();
        let mut state = self.lock();
        let revision = next_task_revision(&mut state);
        let tasks = state.tasks.entry(project.title.clone()).or_default();
        if tasks.iter().any(|task| task.id == *id) {
            return Err(InMemoryStoreError::TaskAlreadyExists { id: id.clone() });
        }
        let locator = pwf_wire::task::TaskFilePath::new(
            format!("/mem/{}/{}.md", project.title.as_ref(), id.as_ref()).into(),
        );
        let record = TaskRecord {
            id: id.clone(),
            title: new.title.to_string(),
            status: TaskStatus::Active,
            created_at: Some(new.created_at),
            completed_at: None,
            commits: None,
            tags: new.tags.map(|tags| render_tags(&tags)),
            effort: new.effort.map(|effort| effort.to_string()),
            priority: new.priority.map(|priority| priority.to_string()),
            blocked_by: new.blocked_by.map_or(
                pwf_wire::task::StoredBlockedBy::Absent,
                pwf_wire::task::StoredBlockedBy::Valid,
            ),
            body: new.body.as_ref().to_owned(),
            source: new.body.into(),
            locator,
            revision,
            attachments: None,
        };
        tasks.push(record);
        Ok(())
    }

    fn commit_task_writes(
        &self,
        project: &Project,
        writes: TaskWriteSet,
    ) -> Result<(), TaskMutationError<Self::Error>> {
        self.commit_task_writes_impl(project, writes)
    }
}

impl InMemoryStore {
    fn commit_task_writes_impl(
        &self,
        project: &Project,
        writes: TaskWriteSet,
    ) -> Result<(), TaskMutationError<InMemoryStoreError>> {
        let mut state = self.lock();
        validate_task_revisions(&state, &project.title, writes.expected())?;

        for write in writes.into_parts().1 {
            apply_task_write(&mut state, &project.title, write)
                .map_err(TaskMutationError::Store)?;
        }
        Ok(())
    }
}

fn apply_task_write(
    state: &mut InMemoryState,
    project: &ProjectName,
    write: TaskWrite,
) -> Result<(), InMemoryStoreError> {
    match write {
        TaskWrite::Patch { id, patch } => {
            let revision = next_task_revision(state);
            let record = state
                .tasks
                .entry(project.clone())
                .or_default()
                .iter_mut()
                .find(|task| task.id == id)
                .ok_or_else(|| InMemoryStoreError::TaskNotFound { id: id.clone() })?;
            apply_task_patch(record, patch);
            record.revision = revision;
        }
        TaskWrite::DeleteNote { id, .. } => {
            let tasks = state.tasks.entry(project.clone()).or_default();
            let before = tasks.len();
            tasks.retain(|task| task.id != id);
            if before == tasks.len() {
                return Err(InMemoryStoreError::TaskNotFound { id });
            }
        }
    }
    Ok(())
}

fn validate_task_revisions(
    state: &InMemoryState,
    project: &ProjectName,
    expected: &[pwf_application::ports::task_vault::ExpectedTaskRevision],
) -> Result<(), TaskMutationError<InMemoryStoreError>> {
    for expectation in expected {
        validate_task_revision(state, project, expectation)?;
    }
    Ok(())
}

fn validate_task_revision(
    state: &InMemoryState,
    project: &ProjectName,
    expected: &pwf_application::ports::task_vault::ExpectedTaskRevision,
) -> Result<(), TaskMutationError<InMemoryStoreError>> {
    let current = state
        .tasks
        .get(project)
        .and_then(|tasks| tasks.iter().find(|task| task.id == expected.id));
    match current {
        Some(record) if record.revision == expected.revision => Ok(()),
        Some(record) => Err(TaskMutationError::StaleTask {
            id: expected.id.clone(),
            expected: expected.revision.clone(),
            current: TaskRevisionState::Present(record.revision.clone()),
        }),
        None => Err(TaskMutationError::StaleTask {
            id: expected.id.clone(),
            expected: expected.revision.clone(),
            current: TaskRevisionState::Missing,
        }),
    }
}

fn apply_task_patch(record: &mut TaskRecord, patch: TaskPatch) {
    patch.status.apply(&mut record.status);
    apply_nullable_patch(&mut record.completed_at, patch.completed_at);
    apply_nullable_patch(&mut record.commits, patch.commits);
    patch.body.map(String::from).apply(&mut record.body);
    patch
        .title
        .map(|title| title.to_string())
        .apply(&mut record.title);
    match patch.blocked_by {
        NullablePatch::Unchanged => {}
        NullablePatch::Clear => record.blocked_by = StoredBlockedBy::Absent,
        NullablePatch::Set(blocked_by) => record.blocked_by = StoredBlockedBy::Valid(blocked_by),
    }
    match patch.effort {
        NullablePatch::Unchanged => {}
        NullablePatch::Clear => record.effort = None,
        NullablePatch::Set(effort) => record.effort = Some(effort.to_string()),
    }
    apply_nullable_patch(
        &mut record.priority,
        patch.priority.map(|priority| priority.to_string()),
    );
    apply_nullable_patch(&mut record.tags, patch.tags.map(|tags| render_tags(&tags)));
}

fn next_task_revision(state: &mut InMemoryState) -> ContentRevision {
    state.next_task_revision = state.next_task_revision.saturating_add(1);
    ContentRevision::try_new(format!("{:064x}", state.next_task_revision)).unwrap()
}

fn render_tags(tags: &TaskTags) -> RawTaskTags {
    RawTaskTags::new(format!(
        "[{}]",
        tags.iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    ))
}

fn apply_nullable_patch<T>(target: &mut Option<T>, patch: NullablePatch<T>) {
    match patch {
        NullablePatch::Unchanged => {}
        NullablePatch::Clear => *target = None,
        NullablePatch::Set(value) => *target = Some(value),
    }
}

impl ProjectNotes for InMemoryStore {
    type Error = InMemoryStoreError;

    fn get_note(
        &self,
        project: &Project,
        id: &NoteId,
    ) -> Result<Option<ProjectNoteRecord>, Self::Error> {
        let state = self.lock();
        Ok(state
            .project_notes
            .get(&project.title)
            .and_then(|notes| notes.iter().find(|note| note.id == *id).cloned())
            .map(|note| ProjectNoteRecord {
                revision: state.project_note_revisions[&note.id].clone(),
                note,
            }))
    }

    fn list_notes(&self, project: &Project) -> Result<Vec<ProjectNote>, Self::Error> {
        if self
            .lock()
            .failures
            .contains(&InMemoryStoreFailure::ListProjectNotes)
        {
            return Err(InMemoryStoreError::Injected {
                operation: "project-note-list",
            });
        }
        Ok(self
            .lock()
            .project_notes
            .get(&project.title)
            .cloned()
            .unwrap_or_default())
    }

    fn insert_note(
        &self,
        project: &Project,
        new: NewProjectNote,
    ) -> Result<ProjectNote, Self::Error> {
        let record = ProjectNote {
            verified: new.verified,
            id: new.id,
            title: new.title,
        };
        let mut state = self.lock();
        let revision = next_task_revision(&mut state);
        state
            .project_note_revisions
            .insert(record.id.clone(), revision);
        state
            .project_note_creations
            .entry(project.title.clone())
            .or_default()
            .push(new.created);
        state
            .project_notes
            .entry(project.title.clone())
            .or_default()
            .push(record.clone());
        Ok(record)
    }

    fn update_note(
        &self,
        project: &Project,
        id: &NoteId,
        patch: ProjectNotePatch,
    ) -> Result<(), Self::Error> {
        let mut state = self.lock();
        let revision = next_task_revision(&mut state);
        state.project_note_revisions.insert(id.clone(), revision);
        state
            .project_note_patches
            .entry(project.title.clone())
            .or_default()
            .push(patch.clone());
        let note = state
            .project_notes
            .entry(project.title.clone())
            .or_default()
            .iter_mut()
            .find(|note| note.id == *id)
            .unwrap();
        drop(patch.verified.apply(&mut note.verified));
        patch.title.apply(&mut note.title);
        Ok(())
    }

    fn delete_note(
        &self,
        project: &Project,
        id: &NoteId,
        expected: &ContentRevision,
    ) -> Result<(), DeleteProjectNoteError<Self::Error>> {
        if self
            .lock()
            .failures
            .contains(&InMemoryStoreFailure::DeleteProjectNote)
        {
            return Err(DeleteProjectNoteError::Store(
                InMemoryStoreError::Injected {
                    operation: "project-note-delete",
                },
            ));
        }
        let mut state = self.lock();
        if state.project_note_revisions.get(id) != Some(expected) {
            return Err(DeleteProjectNoteError::Changed { id: id.clone() });
        }
        state.project_note_revisions.remove(id);
        let notes = state
            .project_notes
            .entry(project.title.clone())
            .or_default();
        let count_before = notes.len();
        notes.retain(|note| note.id != *id);
        assert!(count_before > notes.len(), "delete of unknown project note");
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub(crate) struct ExistingProjectDirectory;

impl ProjectDirectoryClient for ExistingProjectDirectory {
    fn canonicalize(&self, path: &std::path::Path) -> std::io::Result<std::path::PathBuf> {
        Ok(path.to_path_buf())
    }

    fn is_directory(&self, _: &std::path::Path) -> bool {
        true
    }
}
