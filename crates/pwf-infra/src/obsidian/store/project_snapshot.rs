use std::{fmt::Write as _, path::Path};

use pwf_application::ports::{
    project_snapshot::ProjectSnapshotWriter, task_vault::TaskSummaryRecord,
};
use pwf_models::{note::ProjectNote, project::Project, task::TaskStatus};

use super::{ObsidianStore, ObsidianStoreError};
use crate::{
    file_transaction::{FileSnapshot, FileTransaction, snapshot},
    obsidian::{project_snapshot_path, sync_artifact::SyncConflictName},
};

impl ProjectSnapshotWriter for ObsidianStore {
    type Error = ObsidianStoreError;

    fn write_project_snapshot(
        &self,
        project: &Project,
        tasks: &[TaskSummaryRecord],
        notes: &[ProjectNote],
    ) -> Result<(), Self::Error> {
        let directory = self.tasks_path(project)?;
        let path = project_snapshot_path(&directory).ok_or_else(|| {
            ObsidianStoreError::ProjectSnapshotDirectoryNameMissing {
                path: directory.clone(),
            }
        })?;
        std::fs::create_dir_all(&directory)
            .map_err(|source| ObsidianStoreError::CreateProjectDir { source })?;
        remove_snapshot_conflict_copies(&directory, &path).map_err(|source| {
            ObsidianStoreError::WriteProjectSnapshot {
                path: path.clone(),
                source,
            }
        })?;
        let rendered = render_snapshot(tasks, notes).into_bytes();
        let mut transaction = FileTransaction::new();
        snapshot(&path)
            .and_then(|current| {
                // Rewriting identical bytes would still announce a change to file synchronizers.
                if let FileSnapshot::Present(present) = &current
                    && present.bytes() == rendered.as_slice()
                {
                    return Ok(());
                }
                transaction.replace(current, rendered.into_boxed_slice())?;
                transaction.commit()
            })
            .map_err(|source| ObsidianStoreError::WriteProjectSnapshot {
                path,
                source: std::io::Error::other(source),
            })
    }
}

/// Removes Syncthing conflict copies of the generated snapshot, which two boxes can leave when
/// both refresh it from task files that had not finished synchronizing. They hold only derived
/// content that the refresh regenerates.
fn remove_snapshot_conflict_copies(directory: &Path, snapshot: &Path) -> std::io::Result<()> {
    let Some(snapshot_name) = snapshot.file_name().and_then(|name| name.to_str()) else {
        return Ok(());
    };
    for entry in std::fs::read_dir(directory)? {
        let entry = entry?;
        let name = entry.file_name();
        let is_snapshot_copy = name
            .to_str()
            .and_then(SyncConflictName::parse)
            .is_some_and(|copy| copy.original_name() == snapshot_name);
        if is_snapshot_copy && entry.file_type()?.is_file() {
            match std::fs::remove_file(entry.path()) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error),
                _ => {}
            }
        }
    }
    Ok(())
}

fn render_snapshot(tasks: &[TaskSummaryRecord], notes: &[ProjectNote]) -> String {
    let mut tasks: Vec<_> = tasks.iter().collect();
    tasks.sort_unstable_by(|left, right| right.id.cmp(&left.id));
    let mut notes: Vec<_> = notes.iter().collect();
    notes.sort_unstable_by(|left, right| right.id.cmp(&left.id));
    let mut source = String::new();
    for task in tasks {
        let checkbox = match task.status {
            TaskStatus::Active | TaskStatus::Backlog => ' ',
            TaskStatus::Done | TaskStatus::Cancelled => 'x',
        };
        let _ = writeln!(source, "- [{checkbox}] [[{}]]", task.id);
    }
    if !source.is_empty() {
        source.push('\n');
    }
    source.push_str("### Notes\n\n");
    for note in notes {
        let _ = writeln!(source, "- [[{}]]", note.id);
    }
    source
}

#[cfg(test)]
mod tests {
    use std::{assert_matches, fs, path::Path};

    use pwf_application::project::refresh_project_snapshot;
    use pwf_models::{
        note::{NoteId, NoteTitle},
        project::{
            HomeDirectory, ProjectId, ProjectName, ProjectTasks, ProjectTasksKind, ProjectTasksPath,
        },
    };

    use super::*;

    fn project(directory: &Path) -> Project {
        Project {
            id: ProjectId::try_new("FOO").unwrap(),
            title: ProjectName::try_new("foo").unwrap(),
            source: None,
            tasks: ProjectTasks::new(
                ProjectTasksKind::Directory,
                ProjectTasksPath::try_new(directory.to_string_lossy()).unwrap(),
            ),
            obsidian_vault: None,
            created_at: "2026-09-10T00:00:00Z".parse().unwrap(),
            status: pwf_models::project::ProjectStatus::Active,
            snapshot_enabled: true,
            landing: pwf_models::project::ProjectLanding::Off,
        }
    }

    fn summary(id: &str, status: TaskStatus) -> TaskSummaryRecord {
        TaskSummaryRecord {
            id: id.parse().unwrap(),
            locator: pwf_wire::task::TaskFilePath::new(format!("/tasks/{id}.md").into()),
            title: "Task".to_string(),
            status,
            created_at: None,
            tags: None,
            effort: None,
            priority: None,
        }
    }

    fn note(id: &str) -> ProjectNote {
        ProjectNote {
            id: NoteId::try_new(id).unwrap(),
            title: NoteTitle::try_new("Note").unwrap(),
            verified: None,
        }
    }

    #[test]
    fn snapshot_writes_sorted_checkboxes_and_note_links_without_changing_other_files() {
        let directory = tempfile::tempdir().unwrap();
        let tasks_path = directory.path().join("my-project");
        fs::create_dir(&tasks_path).unwrap();
        let store = ObsidianStore::new(HomeDirectory::new(directory.path().to_path_buf()));
        let project = project(&tasks_path);
        let page = b"---\ninvalid: [\n---\nAuthored content\n\xff";
        fs::write(tasks_path.join("personal.md"), page).unwrap();
        let task = "---\nid: FOO-0001\nstatus: active\n---\nTask body\n";
        fs::write(tasks_path.join("FOO-0001.md"), task).unwrap();
        let note_body = "# Authored note\n";
        fs::write(tasks_path.join("FOO-NOTE-0001.md"), note_body).unwrap();
        let tasks = [
            summary("FOO-0002", TaskStatus::Done),
            summary("FOO-0001", TaskStatus::Active),
            summary("FOO-0003", TaskStatus::Cancelled),
            summary("FOO-0004", TaskStatus::Backlog),
        ];
        let notes = [
            note("FOO-NOTE-0001"),
            note("FOO-NOTE-0003"),
            note("FOO-NOTE-0002"),
        ];
        store
            .write_project_snapshot(&project, &tasks, &notes)
            .unwrap();
        assert_eq!(
            fs::read_to_string(tasks_path.join("my-project.md")).unwrap(),
            "- [ ] [[FOO-0004]]\n- [x] [[FOO-0003]]\n- [x] [[FOO-0002]]\n- [ ] [[FOO-0001]]\n\n### Notes\n\n- [[FOO-NOTE-0003]]\n- [[FOO-NOTE-0002]]\n- [[FOO-NOTE-0001]]\n"
        );
        store.write_project_snapshot(&project, &[], &[]).unwrap();
        assert_eq!(
            fs::read_to_string(tasks_path.join("my-project.md")).unwrap(),
            "### Notes\n\n"
        );
        assert_eq!(fs::read(tasks_path.join("personal.md")).unwrap(), page);
        assert_eq!(
            fs::read_to_string(tasks_path.join("FOO-0001.md")).unwrap(),
            task
        );
        assert_eq!(
            fs::read_to_string(tasks_path.join("FOO-NOTE-0001.md")).unwrap(),
            note_body
        );
    }

    #[cfg(unix)]
    #[test]
    fn unchanged_snapshots_keep_their_file_and_conflict_copies_of_them_are_removed() {
        use std::os::unix::fs::MetadataExt as _;

        let directory = tempfile::tempdir().unwrap();
        let tasks_path = directory.path().join("my-project");
        fs::create_dir(&tasks_path).unwrap();
        let store = ObsidianStore::new(HomeDirectory::new(directory.path().to_path_buf()));
        let project = project(&tasks_path);
        let tasks = [summary("FOO-0001", TaskStatus::Active)];
        store.write_project_snapshot(&project, &tasks, &[]).unwrap();
        let snapshot = tasks_path.join("my-project.md");
        let inode = fs::metadata(&snapshot).unwrap().ino();
        let snapshot_copy = tasks_path.join("my-project.sync-conflict-20261024-153012-ABCDEF7.md");
        let task_copy = tasks_path.join("FOO-0001.sync-conflict-20261024-153012-ABCDEF7.md");
        fs::write(&snapshot_copy, "- [ ] [[FOO-0002]]\n").unwrap();
        fs::write(&task_copy, "---\nid: FOO-0001\n---\n").unwrap();

        store.write_project_snapshot(&project, &tasks, &[]).unwrap();

        assert_eq!(fs::metadata(&snapshot).unwrap().ino(), inode);
        assert!(!snapshot_copy.exists());
        assert!(task_copy.exists());
        store
            .write_project_snapshot(&project, &[summary("FOO-0001", TaskStatus::Done)], &[])
            .unwrap();
        assert_ne!(fs::metadata(&snapshot).unwrap().ino(), inode);
    }

    #[test]
    fn snapshot_creates_only_generated_page_in_a_missing_project_directory() {
        let directory = tempfile::tempdir().unwrap();
        let tasks = directory.path().join("my-project");
        let store = ObsidianStore::new(HomeDirectory::new(directory.path().to_path_buf()));
        store
            .write_project_snapshot(&project(&tasks), &[], &[])
            .unwrap();
        assert_eq!(
            fs::read_to_string(tasks.join("my-project.md")).unwrap(),
            "### Notes\n\n"
        );
        assert!(!tasks.join("foo.md").exists());
        assert!(!tasks.join("pwf-index.md").exists());
    }

    #[test]
    fn snapshot_failure_preserves_other_files_tasks_and_notes() {
        let directory = tempfile::tempdir().unwrap();
        let tasks_path = directory.path().join("my-project");
        fs::create_dir(&tasks_path).unwrap();
        let store = ObsidianStore::new(HomeDirectory::new(directory.path().to_path_buf()));
        let project = project(&tasks_path);
        let authored = [
            ("personal.md", "# My page\n"),
            ("FOO-0001.md", "---\nid: FOO-0001\n---\nTask body\n"),
            ("FOO-NOTE-0001.md", "# My note\n"),
        ];
        for (name, source) in authored {
            fs::write(tasks_path.join(name), source).unwrap();
        }
        fs::create_dir(tasks_path.join("my-project.md")).unwrap();
        let error = store
            .write_project_snapshot(
                &project,
                &[summary("FOO-0001", TaskStatus::Active)],
                &[note("FOO-NOTE-0001")],
            )
            .unwrap_err();
        assert_matches!(error, ObsidianStoreError::WriteProjectSnapshot { .. });
        for (name, source) in authored {
            assert_eq!(fs::read_to_string(tasks_path.join(name)).unwrap(), source);
        }
        assert!(tasks_path.join("my-project.md").is_dir());
        assert_eq!(fs::read_dir(&tasks_path).unwrap().count(), 4);
    }

    #[test]
    fn failed_note_read_leaves_the_previous_snapshot_and_other_files_unchanged() {
        let directory = tempfile::tempdir().unwrap();
        let tasks_path = directory.path().join("my-project");
        fs::create_dir(&tasks_path).unwrap();
        let store = ObsidianStore::new(HomeDirectory::new(directory.path().to_path_buf()));
        let project = project(&tasks_path);
        fs::write(
            tasks_path.join("FOO-0001.md"),
            "---\nid: FOO-0001\ntitle: Task\n---\nBody\n",
        )
        .unwrap();
        fs::write(
            tasks_path.join("FOO-NOTE-0001.md"),
            "---\ntype: note\n---\n",
        )
        .unwrap();
        let previous = "- [ ] [[FOO-0001]]\n\n### Notes\n\n- [[FOO-NOTE-0001]]\n";
        let page = "# Unrelated page\n";
        fs::write(tasks_path.join("my-project.md"), previous).unwrap();
        fs::write(tasks_path.join("personal.md"), page).unwrap();

        let result = refresh_project_snapshot::execute(&project, &store, &store, &store);

        assert_matches!(result, Err(pwf_application::project::refresh_project_snapshot::RefreshProjectSnapshotError::ReadNotes(_)));
        assert_eq!(
            fs::read_to_string(tasks_path.join("my-project.md")).unwrap(),
            previous
        );
        assert_eq!(
            fs::read_to_string(tasks_path.join("personal.md")).unwrap(),
            page
        );
    }
}
