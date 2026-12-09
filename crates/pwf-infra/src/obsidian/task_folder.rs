//! Files tasks by status inside a task directory: open tasks at its top level, done and cancelled
//! ones in its `done/` folder, each with the companions named after it.

use std::{
    collections::BTreeSet,
    fs, io,
    path::{Path, PathBuf},
};

use pwf_models::task::{TaskId, TaskStatus};

use super::{
    project_snapshot_backup_path, project_snapshot_path,
    sync_artifact::{SyncConflictName, is_markdown_note},
};
use crate::file_transaction::rename_without_replacing;

const DONE_FOLDER_NAME: &str = "done";
/// Bounds each folder listing; a task directory holds at most 10,000 task files plus sidecars.
const FOLDER_ENTRIES_MAX: usize = 100_000;

/// A folder of a task directory that holds task files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum TaskFolder {
    /// The task directory itself, for active and backlogged tasks.
    Open,
    /// `done/` inside the task directory, for done and cancelled tasks.
    Done,
}

impl TaskFolder {
    pub(crate) const ALL: [Self; 2] = [Self::Open, Self::Done];

    pub(crate) fn for_status(status: TaskStatus) -> Self {
        if status.is_closed() {
            Self::Done
        } else {
            Self::Open
        }
    }

    pub(crate) fn path(self, task_directory: &Path) -> PathBuf {
        match self {
            Self::Open => task_directory.to_path_buf(),
            Self::Done => task_directory.join(DONE_FOLDER_NAME),
        }
    }

    /// The folder directly holding `path`, when it is one of the task directory's folders.
    pub(crate) fn containing(task_directory: &Path, path: &Path) -> Option<Self> {
        let parent = path.parent()?;
        Self::ALL
            .into_iter()
            .find(|folder| parent == folder.path(task_directory))
    }

    /// Reports whether `path` is the `done/` folder of `task_directory`, or an entry in it.
    pub(crate) fn is_done_path(task_directory: &Path, path: &Path) -> bool {
        let done = Self::Done.path(task_directory);
        path == done || path.parent() == Some(done.as_path())
    }
}

/// Selects the entries of one task folder that can be task files: Markdown notes other than the
/// generated project snapshot and its backup, which sit at the top level.
pub(crate) struct TaskFileFilter {
    excluded: [Option<PathBuf>; 2],
}

impl TaskFileFilter {
    /// Takes the folder's own path, which for [`TaskFolder::Open`] is the task directory.
    pub(crate) fn new(folder_path: &Path, folder: TaskFolder) -> Self {
        let excluded = match folder {
            TaskFolder::Open => [
                project_snapshot_path(folder_path),
                project_snapshot_backup_path(folder_path),
            ],
            TaskFolder::Done => [None, None],
        };
        Self { excluded }
    }

    fn admits(&self, path: &Path) -> bool {
        is_markdown_note(path)
            && !self
                .excluded
                .iter()
                .flatten()
                .any(|excluded| excluded == path)
    }

    /// Yields the paths of the admitted entries of the folder's listing, and its read errors.
    pub(crate) fn paths(self, entries: fs::ReadDir) -> impl Iterator<Item = io::Result<PathBuf>> {
        entries.filter_map(move |entry| match entry {
            Ok(entry) => {
                let path = entry.path();
                self.admits(&path).then_some(Ok(path))
            }
            Err(error) => Some(Err(error)),
        })
    }
}

/// Reads the paths of every task folder's entries that can be task files, top level first; a
/// missing `done/` has none.
pub(crate) fn read_task_file_paths(
    task_directory: &Path,
) -> io::Result<impl Iterator<Item = io::Result<PathBuf>>> {
    let open = fs::read_dir(task_directory)?;
    let done_path = TaskFolder::Done.path(task_directory);
    let done = read_folder_if_present(&done_path)?;
    let open_paths = TaskFileFilter::new(task_directory, TaskFolder::Open).paths(open);
    let done_paths = done.map(|done| TaskFileFilter::new(&done_path, TaskFolder::Done).paths(done));
    Ok(open_paths.chain(done_paths.into_iter().flatten()))
}

/// Reads the entries of every task folder, top level first; a missing `done/` has none.
pub(crate) fn read_task_folders(
    task_directory: &Path,
) -> io::Result<impl Iterator<Item = io::Result<fs::DirEntry>>> {
    let open = fs::read_dir(task_directory)?;
    let done = read_folder_if_present(&TaskFolder::Done.path(task_directory))?;
    Ok(open.chain(done.into_iter().flatten()))
}

fn read_folder_if_present(folder: &Path) -> io::Result<Option<fs::ReadDir>> {
    match fs::read_dir(folder) {
        Ok(entries) => Ok(Some(entries)),
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

/// The entry names of each task folder, read once for a filing pass.
pub(crate) struct TaskFolderListing {
    open: BTreeSet<String>,
    done: BTreeSet<String>,
}

impl TaskFolderListing {
    pub(crate) fn read(task_directory: &Path) -> io::Result<Self> {
        Ok(Self {
            open: folder_names(&TaskFolder::Open.path(task_directory))?,
            done: folder_names(&TaskFolder::Done.path(task_directory))?,
        })
    }

    fn names(&self, folder: TaskFolder) -> &BTreeSet<String> {
        match folder {
            TaskFolder::Open => &self.open,
            TaskFolder::Done => &self.done,
        }
    }

    fn names_mut(&mut self, folder: TaskFolder) -> &mut BTreeSet<String> {
        match folder {
            TaskFolder::Open => &mut self.open,
            TaskFolder::Done => &mut self.done,
        }
    }
}

fn folder_names(folder: &Path) -> io::Result<BTreeSet<String>> {
    let Some(entries) = read_folder_if_present(folder)? else {
        return Ok(BTreeSet::new());
    };
    let mut names = BTreeSet::new();
    for entry in entries.take(FOLDER_ENTRIES_MAX) {
        if let Some(name) = entry?.file_name().to_str() {
            names.insert(name.to_string());
        }
    }
    Ok(names)
}

/// A task file, and the status that decides its folder.
pub(crate) struct TaskPlacement<'task> {
    pub(crate) id: &'task TaskId,
    pub(crate) file: &'task Path,
    pub(crate) status: TaskStatus,
}

/// Moves a task file into the folder its status names, then its companions from every other
/// folder: `<ID>/`, `<ID>.*` files such as its plan, and conflict copies of the task file.
/// Each entry moves with one rename that never replaces an existing entry, so a failure leaves
/// the task file readable in one folder and each companion whole in one folder.
///
/// `task_files` lists every task file in the directory, which are never another task's
/// companions. Returns where the task file is when anything moved.
pub(crate) fn file_task(
    task_directory: &Path,
    listing: &mut TaskFolderListing,
    task: &TaskPlacement<'_>,
    task_files: &BTreeSet<PathBuf>,
) -> io::Result<Option<PathBuf>> {
    let Some(current) = TaskFolder::containing(task_directory, task.file) else {
        return Ok(None);
    };
    let Some(file_name) = task.file.file_name().and_then(|name| name.to_str()) else {
        return Ok(None);
    };
    let target = TaskFolder::for_status(task.status);
    let target_path = target.path(task_directory);
    let stranded: Vec<(TaskFolder, String)> = TaskFolder::ALL
        .into_iter()
        .filter(|folder| *folder != target)
        .flat_map(|folder| {
            companions(listing.names(folder), task.id, file_name)
                .filter(|name| !task_files.contains(&folder.path(task_directory).join(name)))
                .map(move |name| (folder, name.to_string()))
                .collect::<Vec<_>>()
        })
        .collect();
    if current == target && stranded.is_empty() {
        return Ok(None);
    }
    create_folder(&target_path)?;
    let destination = target_path.join(file_name);
    if current != target {
        rename_without_replacing(task.file, &destination)?;
        listing.names_mut(current).remove(file_name);
        listing.names_mut(target).insert(file_name.to_string());
    }
    let mut first_error = None;
    for (folder, name) in stranded {
        let from = folder.path(task_directory).join(&name);
        match rename_without_replacing(&from, &target_path.join(&name)) {
            Ok(()) => {
                listing.names_mut(folder).remove(&name);
                listing.names_mut(target).insert(name);
            }
            Err(error) => {
                first_error.get_or_insert(error);
            }
        }
    }
    first_error.map_or(Ok(Some(destination)), Err)
}

/// Names in a folder that belong to a task: its documents directory `<ID>`, files `<ID>.*`,
/// and conflict copies of its task file, excluding the task file itself.
fn companions<'names>(
    names: &'names BTreeSet<String>,
    id: &TaskId,
    task_file_name: &'names str,
) -> impl Iterator<Item = &'names str> {
    let id = id.as_ref().to_string();
    let stem = task_file_name
        .strip_suffix(".md")
        .unwrap_or(task_file_name)
        .to_string();
    let by_id = names_starting_with(names, id.clone())
        .filter(move |name| name.len() == id.len() || name.as_bytes().get(id.len()) == Some(&b'.'));
    let by_stem = names_starting_with(names, format!("{stem}.")).filter(move |name| {
        SyncConflictName::parse(name).is_some_and(|copy| copy.original_name() == task_file_name)
    });
    by_id
        .chain(by_stem)
        .filter(move |name| *name != task_file_name)
        .collect::<BTreeSet<_>>()
        .into_iter()
}

fn names_starting_with(names: &BTreeSet<String>, prefix: String) -> impl Iterator<Item = &str> {
    names
        .range(prefix.clone()..)
        .map(String::as_str)
        .take_while(move |name| name.starts_with(prefix.as_str()))
}

fn create_folder(folder: &Path) -> io::Result<()> {
    match fs::create_dir(folder) {
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists && folder.is_dir() => Ok(()),
        result => result,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn placement<'task>(
        id: &'task TaskId,
        file: &'task Path,
        status: TaskStatus,
    ) -> TaskPlacement<'task> {
        TaskPlacement { id, file, status }
    }

    #[test]
    fn only_the_top_level_task_folder_excludes_the_project_snapshot() {
        let root = Path::new("/tasks/FOO");
        let open = TaskFileFilter::new(root, TaskFolder::Open);
        let done_path = TaskFolder::Done.path(root);
        let done = TaskFileFilter::new(&done_path, TaskFolder::Done);
        let conflict_copy = "FOO-0001.sync-conflict-20261024-153012-ABCDEF7.md";

        assert!(open.admits(&root.join("FOO-0001.md")));
        for name in ["FOO.md", "FOO.backup.md", conflict_copy, "FOO-0001.txt"] {
            assert!(!open.admits(&root.join(name)), "{name}");
        }
        for name in ["done.md", "done.backup.md", "FOO.md", "FOO-0001.md"] {
            assert!(done.admits(&done_path.join(name)), "{name}");
        }
        assert!(!done.admits(&done_path.join(conflict_copy)));
    }

    #[test]
    fn closing_moves_the_task_and_its_companions_but_not_other_tasks() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        for name in [
            "FOO-0001.md",
            "FOO-0001.plan.md",
            "FOO-0001.review.md",
            "FOO-0001.sync-conflict-20261024-153012-ABCDEF7.md",
            "FOO-00010.md",
            "FOO-0002.md",
        ] {
            fs::write(root.join(name), name).unwrap();
        }
        fs::create_dir(root.join("FOO-0001")).unwrap();
        fs::write(root.join("FOO-0001/notes.md"), "notes").unwrap();
        let id = TaskId::try_new("FOO-0001").unwrap();
        let file = root.join("FOO-0001.md");
        let task_files = [
            file.clone(),
            root.join("FOO-00010.md"),
            root.join("FOO-0002.md"),
        ]
        .into_iter()
        .collect();
        let mut listing = TaskFolderListing::read(root).unwrap();

        let moved = file_task(
            root,
            &mut listing,
            &placement(&id, &file, TaskStatus::Done),
            &task_files,
        )
        .unwrap();

        assert_eq!(
            moved.as_deref(),
            Some(root.join("done/FOO-0001.md").as_path())
        );
        let mut done: Vec<_> = fs::read_dir(root.join("done"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        done.sort();
        assert_eq!(
            done,
            [
                "FOO-0001",
                "FOO-0001.md",
                "FOO-0001.plan.md",
                "FOO-0001.review.md",
                "FOO-0001.sync-conflict-20261024-153012-ABCDEF7.md",
            ]
        );
        assert_eq!(
            fs::read_to_string(root.join("done/FOO-0001/notes.md")).unwrap(),
            "notes"
        );
        assert!(root.join("FOO-00010.md").exists());
        assert!(root.join("FOO-0002.md").exists());

        let reopened = file_task(
            root,
            &mut listing,
            &placement(&id, &root.join("done/FOO-0001.md"), TaskStatus::Backlog),
            &task_files,
        )
        .unwrap();
        assert_eq!(reopened, Some(file));
        assert!(root.join("FOO-0001.plan.md").exists());
        assert!(root.join("FOO-0001/notes.md").exists());
        assert_eq!(fs::read_dir(root.join("done")).unwrap().count(), 0);
    }

    #[test]
    fn descriptive_task_files_take_their_conflict_copies_along() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        fs::write(root.join("write docs.md"), "task").unwrap();
        fs::write(
            root.join("write docs.sync-conflict-20261024-153012-ABCDEF7.md"),
            "copy",
        )
        .unwrap();
        fs::write(root.join("write docs later.md"), "other").unwrap();
        let id = TaskId::try_new("FOO-0003").unwrap();
        let file = root.join("write docs.md");
        let mut listing = TaskFolderListing::read(root).unwrap();

        file_task(
            root,
            &mut listing,
            &placement(&id, &file, TaskStatus::Cancelled),
            &[file.clone()].into_iter().collect(),
        )
        .unwrap();

        assert!(root.join("done/write docs.md").exists());
        assert!(
            root.join("done/write docs.sync-conflict-20261024-153012-ABCDEF7.md")
                .exists()
        );
        assert!(root.join("write docs later.md").exists());
    }

    #[test]
    fn an_occupied_destination_keeps_the_task_where_it_is() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        fs::create_dir(root.join("done")).unwrap();
        fs::write(root.join("FOO-0001.md"), "open").unwrap();
        fs::write(root.join("done/FOO-0001.md"), "other").unwrap();
        let id = TaskId::try_new("FOO-0001").unwrap();
        let file = root.join("FOO-0001.md");
        let mut listing = TaskFolderListing::read(root).unwrap();

        let error = file_task(
            root,
            &mut listing,
            &placement(&id, &file, TaskStatus::Done),
            &BTreeSet::new(),
        )
        .unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read_to_string(&file).unwrap(), "open");
        assert_eq!(
            fs::read_to_string(root.join("done/FOO-0001.md")).unwrap(),
            "other"
        );
    }

    #[test]
    fn a_filed_task_gathers_companions_left_in_the_other_folder() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        fs::create_dir(root.join("done")).unwrap();
        fs::write(root.join("done/FOO-0001.md"), "task").unwrap();
        fs::write(root.join("FOO-0001.plan.md"), "plan").unwrap();
        let id = TaskId::try_new("FOO-0001").unwrap();
        let file = root.join("done/FOO-0001.md");
        let mut listing = TaskFolderListing::read(root).unwrap();

        file_task(
            root,
            &mut listing,
            &placement(&id, &file, TaskStatus::Done),
            &[file.clone()].into_iter().collect(),
        )
        .unwrap();

        assert!(root.join("done/FOO-0001.plan.md").exists());
        assert!(!root.join("FOO-0001.plan.md").exists());
    }
}
