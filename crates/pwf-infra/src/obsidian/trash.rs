use std::{
    fs, io,
    path::{Path, PathBuf},
};

use pwf_wire::task::{TaskAttachment, TaskAttachments};

use super::ObsidianStoreError;

/// Trash paths for a task file and its existing attachments, sharing one free numbered suffix.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct TaskTrashDestinations {
    pub(super) task: PathBuf,
    pub(super) plan: Option<PathBuf>,
    pub(super) docs: Option<PathBuf>,
}

pub(super) fn task_trash_destinations(
    task_path: &Path,
    attachments: &TaskAttachments,
    trash_directory: &Path,
) -> Result<TaskTrashDestinations, ObsidianStoreError> {
    require_trash_directory(trash_directory)?;
    let missing_name = || ObsidianStoreError::TaskFileNameMissing {
        path: task_path.to_path_buf(),
    };
    let file_name = task_path.file_name().ok_or_else(missing_name)?;
    let stem = task_path.file_stem().ok_or_else(missing_name)?;
    let entry_count = trash_entry_count(trash_directory)
        .map_err(|source| ObsidianStoreError::TaskMutationFilesystem { source })?;
    let attachment_name = |attachment: &TaskAttachment, suffix: &str| {
        let name = attachment.path.file_name()?.to_string_lossy();
        let renamed = match name.strip_suffix(".plan.md") {
            Some(id) => format!("{id}{suffix}.plan.md"),
            None => format!("{name}{suffix}"),
        };
        attachment.exists.then(|| trash_directory.join(renamed))
    };
    let mut candidate = TaskTrashDestinations {
        task: trash_directory.join(file_name),
        plan: attachment_name(&attachments.plan, ""),
        docs: attachment_name(&attachments.docs, ""),
    };
    for number in 1..=entry_count {
        let occupied = [
            Some(&candidate.task),
            candidate.plan.as_ref(),
            candidate.docs.as_ref(),
        ]
        .into_iter()
        .flatten()
        .map(|path| path_occupied(path))
        .collect::<io::Result<Vec<_>>>()
        .map_err(|source| ObsidianStoreError::TaskMutationFilesystem { source })?;
        if !occupied.contains(&true) {
            break;
        }
        let suffix = format!(" ({number})");
        let mut name = stem.to_os_string();
        name.push(&suffix);
        if let Some(extension) = task_path.extension() {
            name.push(".");
            name.push(extension);
        }
        candidate = TaskTrashDestinations {
            task: trash_directory.join(name),
            plan: attachment_name(&attachments.plan, &suffix),
            docs: attachment_name(&attachments.docs, &suffix),
        };
    }
    Ok(candidate)
}

pub(super) fn require_trash_directory(directory: &Path) -> Result<(), ObsidianStoreError> {
    if !directory.is_dir() {
        return Err(ObsidianStoreError::TaskTrashDirectory {
            path: directory.to_path_buf(),
        });
    }
    Ok(())
}

fn trash_entry_count(directory: &Path) -> io::Result<usize> {
    fs::read_dir(directory)?.map(|entry| entry.map(|_| 1)).sum()
}

fn path_occupied(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trash_names_skip_directories_and_use_the_first_available_suffix() {
        let vault = tempfile::tempdir().unwrap();
        fs::create_dir(vault.path().join(".obsidian")).unwrap();
        let trash = vault.path().join(".trash");
        fs::create_dir_all(trash.join("PWF-0208.md")).unwrap();
        for name in ["PWF-0208 (1).md", "PWF-0208 (3).md"] {
            fs::write(trash.join(name), "previously removed task").unwrap();
        }

        let destinations = task_trash_destinations(
            &vault.path().join("PWF-0208.md"),
            &attachments(vault.path(), false, false),
            &trash,
        )
        .unwrap();

        assert_eq!(destinations.task, trash.join("PWF-0208 (2).md"));
        assert_eq!((destinations.plan, destinations.docs), (None, None));
    }

    fn attachments(directory: &Path, plan: bool, docs: bool) -> TaskAttachments {
        TaskAttachments {
            plan: TaskAttachment {
                path: directory.join("PWF-0208.plan.md"),
                exists: plan,
            },
            docs: TaskAttachment {
                path: directory.join("PWF-0208"),
                exists: docs,
            },
        }
    }

    #[test]
    fn attachments_share_the_first_suffix_free_for_every_trashed_entry() {
        let vault = tempfile::tempdir().unwrap();
        let trash = vault.path().join(".trash");
        fs::create_dir_all(trash.join("PWF-0208")).unwrap();
        fs::write(trash.join("PWF-0208 (1).plan.md"), "older plan").unwrap();

        let destinations = task_trash_destinations(
            &vault.path().join("PWF-0208.md"),
            &attachments(vault.path(), true, true),
            &trash,
        )
        .unwrap();

        assert_eq!(
            destinations,
            TaskTrashDestinations {
                task: trash.join("PWF-0208 (2).md"),
                plan: Some(trash.join("PWF-0208 (2).plan.md")),
                docs: Some(trash.join("PWF-0208 (2)")),
            }
        );
    }
}
