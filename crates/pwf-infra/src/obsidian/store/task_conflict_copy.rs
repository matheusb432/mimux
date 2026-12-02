//! Finds Syncthing conflict copies of task files and moves or removes them.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use pwf_application::ports::task_conflict_copies::{
    ConflictedTask, RenumberedConflictCopy, TaskConflictCopies, TaskConflictCopy, TaskIdentity,
};
use pwf_models::{project::Project, task::TaskId};
use pwf_wire::task::TaskFilePath;

use super::{ObsidianStore, ObsidianStoreError};
use crate::{
    file_transaction::{
        FileSnapshot, FileTransaction, PresentFileSnapshot, content_revision, snapshot,
    },
    obsidian::{
        MarkdownFile,
        identity::{TaskRead, parse_task_metadata},
        sync_artifact::SyncConflictName,
        task_folder::TaskFolder,
    },
};

const DIRECTORY_ENTRIES_MAX: usize = 100_000;
const COPY_BYTES_MAX: u64 = 4 * 1024 * 1024;

/// A conflict copy's content and the task it describes.
struct CopyRead {
    path: PathBuf,
    source: String,
    id: TaskId,
    identity: TaskIdentity,
}

impl TaskConflictCopies for ObsidianStore {
    type Error = ObsidianStoreError;

    fn list_task_conflict_copies(
        &self,
        project: &Project,
    ) -> Result<Vec<TaskConflictCopy>, Self::Error> {
        let directory = self.tasks_path(project)?;
        let mut copies = Vec::new();
        for folder in TaskFolder::ALL {
            copies.extend(read_task_copies(&folder.path(&directory))?);
        }
        if copies.is_empty() {
            return Ok(Vec::new());
        }
        // Every task's source, read once, finds the original and any earlier renumbering. A copy
        // of an ID that several files hold has no original, so it stays for review.
        let tasks = self.map_task_files(project, TaskRead::Source, |id, _, file, _| {
            Ok((id, file.source().to_string()))
        })?;
        let tasks: Vec<(TaskId, String, MarkdownFile)> = tasks
            .tasks
            .into_iter()
            .map(|((id, source), file)| (id, source, file))
            .collect();
        Ok(copies
            .into_iter()
            .map(|copy| {
                let original =
                    tasks
                        .iter()
                        .find(|(id, _, _)| *id == copy.id)
                        .map(|(_, source, file)| ConflictedTask {
                            identity: identity_of(file).unwrap_or(TaskIdentity {
                                created_at: None,
                                title: None,
                            }),
                            identical: *source == copy.source,
                        });
                let renumbered_as = tasks
                    .iter()
                    .filter(|(id, _, _)| *id != copy.id)
                    .find(|(id, source, _)| {
                        renumbered_source(&copy.path, &copy.source, id).as_deref()
                            == Some(source.as_str())
                    })
                    .map(|(id, _, _)| id.clone());
                TaskConflictCopy {
                    revision: content_revision(copy.source.as_bytes()),
                    locator: TaskFilePath::new(copy.path),
                    id: copy.id,
                    identity: copy.identity,
                    original,
                    renumbered_as,
                }
            })
            .collect())
    }

    fn renumber_task_conflict_copy(
        &self,
        project: &Project,
        copy: &TaskConflictCopy,
        id: &TaskId,
    ) -> Result<RenumberedConflictCopy, Self::Error> {
        let directory = self.tasks_path(project)?;
        let path = copy.locator.as_path();
        let observed = unchanged_copy(copy)?;
        let source = std::str::from_utf8(observed.bytes()).map_err(|source| {
            conflict_error(path, io::Error::new(io::ErrorKind::InvalidData, source))
        })?;
        let renumbered = renumbered_source(path, source, id).ok_or_else(|| {
            conflict_error(path, io::Error::other("the copy has no frontmatter ID"))
        })?;
        // The renumbered task starts in the copy's folder; filing moves it if its status differs.
        let folder = path.parent().unwrap_or(&directory);
        let destination = folder.join(format!("{id}.md"));
        let published = MarkdownFile::create_rendered_new(&destination, renumbered);
        self.invalidate_task_index(&directory);
        published.map_err(|source| conflict_error(&destination, source.into_io_error()))?;
        let sidecars = move_sidecars(folder, path, &copy.id, id)
            .map_err(|source| conflict_error(path, source))?;
        remove_observed(observed)?;
        self.invalidate_task_index(&directory);
        Ok(RenumberedConflictCopy {
            task: TaskFilePath::new(destination),
            sidecars: sidecars.into_iter().map(TaskFilePath::new).collect(),
        })
    }

    fn remove_task_conflict_copy(
        &self,
        project: &Project,
        copy: &TaskConflictCopy,
    ) -> Result<(), Self::Error> {
        let directory = self.tasks_path(project)?;
        remove_observed(unchanged_copy(copy)?)?;
        self.invalidate_task_index(&directory);
        Ok(())
    }
}

fn conflict_error(path: &Path, source: io::Error) -> ObsidianStoreError {
    ObsidianStoreError::ResolveConflictCopy {
        path: path.to_path_buf(),
        source,
    }
}

/// Lists conflict copies of task files in one task folder, skipping copies of plans, notes, and
/// other files.
fn read_task_copies(directory: &Path) -> Result<Vec<CopyRead>, ObsidianStoreError> {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            return Ok(Vec::new());
        }
        Err(source) => return Err(ObsidianStoreError::ReadTaskFile { source }),
    };
    let mut copies = Vec::new();
    for entry in entries.take(DIRECTORY_ENTRIES_MAX) {
        let entry = entry.map_err(|source| ObsidianStoreError::ReadTaskFile { source })?;
        let path = entry.path();
        let is_task_copy = path
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(SyncConflictName::parse)
            .is_some_and(|copy| {
                let original = copy.original_name();
                let original = Path::new(&original);
                original
                    .extension()
                    .is_some_and(|extension| extension == "md")
                    && original.file_stem().is_some_and(|stem| {
                        Path::new(stem)
                            .extension()
                            .is_none_or(|kind| kind != "plan")
                    })
            });
        if !is_task_copy
            || !entry
                .metadata()
                .is_ok_and(|metadata| metadata.is_file() && metadata.len() <= COPY_BYTES_MAX)
        {
            continue;
        }
        // An unreadable or non-task copy is left for the user like any other file.
        let Ok(file) = MarkdownFile::read_source(&path) else {
            continue;
        };
        let Some(identity) = identity_of(&file) else {
            continue;
        };
        let Some(id) = task_id_of(&file) else {
            continue;
        };
        copies.push(CopyRead {
            source: file.source().to_string(),
            path,
            id,
            identity,
        });
    }
    copies.sort_by(|left, right| left.path.cmp(&right.path));
    Ok(copies)
}

fn task_id_of(file: &MarkdownFile) -> Option<TaskId> {
    let frontmatter = file.frontmatter_view().ok()??;
    parse_task_metadata(file.path(), &frontmatter)
        .ok()?
        .map(|(id, _)| id)
}

fn identity_of(file: &MarkdownFile) -> Option<TaskIdentity> {
    let frontmatter = file.frontmatter_view().ok()??;
    let (_, title) = parse_task_metadata(file.path(), &frontmatter).ok()??;
    Some(TaskIdentity {
        created_at: frontmatter
            .get("created_at")
            .ok()
            .flatten()
            .map(|value| value.trim().trim_matches(['"', '\'']).to_string()),
        title,
    })
}

/// Returns the copy's bytes with only its frontmatter ID replaced, so that every box renders a
/// renumbered copy identically.
fn renumbered_source(path: &Path, source: &str, id: &TaskId) -> Option<String> {
    let mut file = MarkdownFile::from_source(path, source.to_string());
    file.set_property_rendered("id", Some(id.as_ref()), &[])
        .ok()?;
    Some(file.source().to_string())
}

fn unchanged_copy(copy: &TaskConflictCopy) -> Result<PresentFileSnapshot, ObsidianStoreError> {
    let path = copy.locator.as_path();
    match snapshot(path).map_err(|source| conflict_error(path, io::Error::other(source)))? {
        FileSnapshot::Present(observed) if *observed.revision() == copy.revision => Ok(observed),
        _ => Err(conflict_error(
            path,
            io::Error::other("the copy changed since it was listed"),
        )),
    }
}

fn remove_observed(observed: PresentFileSnapshot) -> Result<(), ObsidianStoreError> {
    let path = observed.path().to_path_buf();
    let mut transaction = FileTransaction::new();
    transaction
        .remove(observed)
        .and_then(|()| transaction.commit())
        .map_err(|source| conflict_error(&path, io::Error::other(source)))
}

/// Moves the plan conflict copy and documents-directory conflict copies that the same device
/// left with the task copy; sidecars that conflicted on another device stay.
fn move_sidecars(
    directory: &Path,
    copy: &Path,
    from: &TaskId,
    to: &TaskId,
) -> io::Result<Vec<PathBuf>> {
    let Some(device) = copy
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(SyncConflictName::parse)
        .map(|name| name.device().to_string())
    else {
        return Ok(Vec::new());
    };
    let mut moved = Vec::new();
    let plan_name = format!("{from}.plan.md");
    let plans = same_device_copies(directory, &device, |original| original == plan_name)?;
    if let [plan] = plans.as_slice() {
        let destination = directory.join(format!("{to}.plan.md"));
        if move_without_replacing(plan, &destination)? {
            moved.push(destination);
        }
    }
    let documents = directory.join(from.as_ref());
    if documents.is_dir() {
        for entry in same_device_copies(&documents, &device, |_| true)? {
            let Some(original) = entry
                .file_name()
                .and_then(|name| name.to_str())
                .and_then(SyncConflictName::parse)
                .map(|name| name.original_name())
            else {
                continue;
            };
            let target = directory.join(to.as_ref());
            fs::create_dir_all(&target)?;
            let destination = target.join(original);
            if move_without_replacing(&entry, &destination)? {
                moved.push(destination);
            }
        }
    }
    Ok(moved)
}

fn same_device_copies(
    directory: &Path,
    device: &str,
    original: impl Fn(&str) -> bool,
) -> io::Result<Vec<PathBuf>> {
    let mut copies = Vec::new();
    for entry in fs::read_dir(directory)?.take(DIRECTORY_ENTRIES_MAX) {
        let entry = entry?;
        let name = entry.file_name();
        let matches = name
            .to_str()
            .and_then(SyncConflictName::parse)
            .is_some_and(|copy| copy.device() == device && original(&copy.original_name()));
        if matches && entry.file_type()?.is_file() {
            copies.push(entry.path());
        }
    }
    copies.sort();
    Ok(copies)
}

fn move_without_replacing(source: &Path, destination: &Path) -> io::Result<bool> {
    if destination.try_exists()? {
        return Ok(false);
    }
    fs::rename(source, destination)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use pwf_models::project::{
        HomeDirectory, ProjectName, ProjectTasks, ProjectTasksKind, ProjectTasksPath,
    };

    use super::*;

    const COPY: &str = "FOO-0001.sync-conflict-20261024-153012-ABCDEF7.md";
    const OTHER: &str = "---\nid: FOO-0001\ntitle: Other\nstatus: active\ncreated_at: 2026-10-24T10:05:00Z\n---\nBody\n";

    fn fixture() -> (tempfile::TempDir, ObsidianStore, Project) {
        let directory = tempfile::tempdir().unwrap();
        let project = Project {
            id: "FOO".parse().unwrap(),
            title: ProjectName::try_new("foo").unwrap(),
            source: None,
            tasks: ProjectTasks::new(
                ProjectTasksKind::Directory,
                ProjectTasksPath::try_new(directory.path().to_string_lossy()).unwrap(),
            ),
            obsidian_vault: None,
            created_at: "2026-10-24T00:00:00Z".parse().unwrap(),
            status: pwf_models::project::ProjectStatus::Active,
            snapshot_enabled: false,
            landing: pwf_models::project::ProjectLanding::Off,
        };
        std::fs::write(
            directory.path().join("FOO-0001.md"),
            "---\nid: FOO-0001\ntitle: Task\nstatus: active\ncreated_at: 2026-10-24T10:00:00Z\n---\nBody\n",
        )
        .unwrap();
        let store = ObsidianStore::new(HomeDirectory::new(directory.path().to_path_buf()));
        (directory, store, project)
    }

    #[test]
    fn copies_report_their_original_and_an_earlier_renumbering() {
        let (directory, store, project) = fixture();
        std::fs::write(directory.path().join(COPY), OTHER).unwrap();
        std::fs::write(
            directory
                .path()
                .join("FOO-0001.plan.sync-conflict-20261024-153012-ABCDEF7.md"),
            "# Plan\n",
        )
        .unwrap();

        let copies = store.list_task_conflict_copies(&project).unwrap();
        assert_eq!(copies.len(), 1);
        let copy = &copies[0];
        assert_eq!(copy.id.as_ref(), "FOO-0001");
        assert_eq!(copy.identity.title.as_deref(), Some("Other"));
        let original = copy.original.as_ref().unwrap();
        assert_eq!(
            original.identity.created_at.as_deref(),
            Some("2026-10-24T10:00:00Z")
        );
        assert!(!original.identical);
        assert_eq!(copy.renumbered_as, None);

        std::fs::write(
            directory.path().join("FOO-0002.md"),
            OTHER.replace("id: FOO-0001", "id: FOO-0002"),
        )
        .unwrap();
        let copies = store.list_task_conflict_copies(&project).unwrap();
        assert_eq!(
            copies[0].renumbered_as.as_ref().map(AsRef::as_ref),
            Some("FOO-0002")
        );
    }

    #[test]
    fn renumbering_moves_sidecar_copies_from_the_same_device_only() {
        let (directory, store, project) = fixture();
        let root = directory.path();
        std::fs::write(root.join(COPY), OTHER).unwrap();
        std::fs::create_dir(root.join("FOO-0001")).unwrap();
        let documents = [
            ("notes.sync-conflict-20261024-153012-ABCDEF7.md", "mine"),
            ("notes.sync-conflict-20261024-153012-ZYXWVU2.md", "theirs"),
        ];
        for (name, content) in documents {
            std::fs::write(root.join("FOO-0001").join(name), content).unwrap();
        }
        let copy = store.list_task_conflict_copies(&project).unwrap().remove(0);

        let renumbered = store
            .renumber_task_conflict_copy(&project, &copy, &"FOO-0002".parse().unwrap())
            .unwrap();

        assert_eq!(renumbered.task.as_path(), root.join("FOO-0002.md"));
        assert_eq!(
            renumbered.sidecars,
            [TaskFilePath::new(root.join("FOO-0002/notes.md"))]
        );
        assert_eq!(
            std::fs::read_to_string(root.join("FOO-0002/notes.md")).unwrap(),
            "mine"
        );
        assert!(root.join("FOO-0001").join(documents[1].0).exists());
        assert!(!root.join(COPY).exists());
        assert_eq!(
            store.list_task_conflict_copies(&project).unwrap(),
            Vec::<TaskConflictCopy>::new()
        );
    }

    #[test]
    fn a_copy_edited_after_it_was_listed_is_left_in_place() {
        let (directory, store, project) = fixture();
        std::fs::write(directory.path().join(COPY), OTHER).unwrap();
        let copy = store.list_task_conflict_copies(&project).unwrap().remove(0);
        std::fs::write(directory.path().join(COPY), format!("{OTHER}More\n")).unwrap();

        assert!(store.remove_task_conflict_copy(&project, &copy).is_err());
        assert!(
            store
                .renumber_task_conflict_copy(&project, &copy, &"FOO-0002".parse().unwrap())
                .is_err()
        );
        assert!(directory.path().join(COPY).exists());
        assert!(!directory.path().join("FOO-0002.md").exists());
    }
}
