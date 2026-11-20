//! Finds the worktree a landing takes to main, and empties and unregisters it afterwards while
//! keeping its folder, because the caller's shell usually stands in it.

use std::{
    io,
    path::{Path, PathBuf},
};

use pwf_models::session::SessionBranch;

use crate::{
    LandError,
    git::{Git, GitError, MAIN_BRANCH, WorktreeEntry},
};

/// Bounds the folders scanned for earlier landings' emptied worktrees and the artifact files moved.
const DIRECTORY_ENTRIES_MAX: usize = 100_000;
/// The main checkout's folder for files that outlive a worktree, by the convention of the
/// projects that use it; a worktree's ignored `.artifacts/` moves there before it is emptied.
const ARTIFACTS_DIRECTORY: &str = ".artifacts";

/// A linked worktree of a checkout whose main branch is checked out in that checkout.
#[derive(Debug, Clone)]
pub(crate) struct LandingWorktree {
    pub checkout: PathBuf,
    pub path: PathBuf,
    pub branch: String,
}

/// The linked worktree on the tasks' session branch, in the project's repository or else in the
/// repository holding `directory`, else the linked worktree containing `directory`. Looking in
/// `directory`'s repository lands a task whose work happened in another project's repository.
pub(crate) async fn locate(
    git: Git,
    project_repository: Option<&Path>,
    session_branch: &SessionBranch,
    directory: &Path,
) -> Result<LandingWorktree, LandError> {
    if let Some(repository) = project_repository {
        // A project directory outside Git holds no worktree, which leaves `directory`'s
        // repository to search.
        let entries = git.worktrees(repository).await.unwrap_or_default();
        if let Some(worktree) = on_session_branch(&entries, session_branch) {
            return Ok(worktree);
        }
    }
    let no_worktree = || LandError::NoWorktree {
        branch: session_branch.to_string(),
        directory: directory.to_path_buf(),
    };
    let Some(toplevel) = git
        .run(directory, &["rev-parse", "--show-toplevel"])
        .await
        .ok()
        .map(PathBuf::from)
    else {
        return Err(no_worktree());
    };
    let entries = git.worktrees(directory).await?;
    if let Some(worktree) = on_session_branch(&entries, session_branch) {
        return Ok(worktree);
    }
    let Some((checkout, linked)) = entries.split_first() else {
        return Err(no_worktree());
    };
    if same(&checkout.path, &toplevel) {
        return Err(LandError::InMainCheckout {
            checkout: checkout.path.clone(),
            branch: session_branch.to_string(),
        });
    }
    let entry = linked
        .iter()
        .find(|entry| same(&entry.path, &toplevel))
        .ok_or_else(no_worktree)?;
    match entry.branch.as_deref() {
        None | Some(MAIN_BRANCH) => Err(LandError::NoTaskBranch {
            worktree: entry.path.clone(),
        }),
        Some(branch) => Ok(LandingWorktree {
            checkout: checkout.path.clone(),
            path: entry.path.clone(),
            branch: branch.to_string(),
        }),
    }
}

/// The linked worktree on the session branch among one repository's worktrees, whose first entry
/// is the main checkout.
fn on_session_branch(
    entries: &[WorktreeEntry],
    session_branch: &SessionBranch,
) -> Option<LandingWorktree> {
    let (checkout, linked) = entries.split_first()?;
    linked
        .iter()
        .find(|entry| entry.branch.as_deref() == Some(session_branch.as_ref()))
        .map(|entry| LandingWorktree {
            checkout: checkout.path.clone(),
            path: entry.path.clone(),
            branch: session_branch.to_string(),
        })
}

fn same(left: &Path, right: &Path) -> bool {
    match (left.canonicalize(), right.canonicalize()) {
        (Ok(left), Ok(right)) => left == right,
        _ => left == right,
    }
}

/// The worktree's artifact files, relative to its `.artifacts/`, when Git ignores that folder;
/// a tracked one lands with the branch instead.
pub(crate) async fn ignored_artifacts(
    git: Git,
    worktree: &Path,
) -> Result<Vec<PathBuf>, LandError> {
    let root = worktree.join(ARTIFACTS_DIRECTORY);
    if !root.is_dir()
        || !git
            .holds(worktree, &["check-ignore", "--quiet", ARTIFACTS_DIRECTORY])
            .await?
    {
        return Ok(Vec::new());
    }
    let listed = worktree.join(ARTIFACTS_DIRECTORY);
    blocking(move || artifact_files(&root), Into::into)
        .await
        .map_err(|source| LandError::Filesystem {
            action: "listing the worktree's artifacts in",
            path: listed,
            source,
        })
}

fn artifact_files(root: &Path) -> io::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    let mut pending = vec![PathBuf::new()];
    let mut visited = 0_usize;
    while let Some(relative) = pending.pop() {
        for entry in std::fs::read_dir(root.join(&relative))? {
            visited += 1;
            if visited > DIRECTORY_ENTRIES_MAX {
                return Err(io::Error::other(format!(
                    "more than {DIRECTORY_ENTRIES_MAX} entries"
                )));
            }
            let entry = entry?;
            let path = relative.join(entry.file_name());
            if entry.file_type()?.is_dir() {
                pending.push(path);
            } else {
                files.push(path);
            }
        }
    }
    files.sort();
    Ok(files)
}

/// Artifact paths the main checkout already holds, which moving would overwrite.
pub(crate) fn artifact_clashes(checkout: &Path, artifacts: &[PathBuf]) -> Vec<PathBuf> {
    let target = checkout.join(ARTIFACTS_DIRECTORY);
    artifacts
        .iter()
        .filter(|relative| target.join(relative).symlink_metadata().is_ok())
        .cloned()
        .collect()
}

#[derive(Debug, thiserror::Error)]
pub enum WorktreeRemovalError {
    #[error(transparent)]
    Git(#[from] GitError),
    #[error("{action} {} failed: {source}", path.display())]
    Filesystem {
        action: &'static str,
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("{} is not a worktree of {}", worktree.display(), checkout.display())]
    Foreign {
        worktree: PathBuf,
        checkout: PathBuf,
    },
}

/// Moves the ignored artifacts into the main checkout, removes the folders earlier landings
/// emptied, empties this worktree's folder, drops its registration, and deletes its branch.
///
/// Its own registration is dropped directly rather than through `git worktree prune`, which
/// would also drop every other worktree whose folder is merely absent right now.
pub(crate) async fn remove(
    git: Git,
    worktree: &LandingWorktree,
    artifacts: Vec<PathBuf>,
) -> Result<(), WorktreeRemovalError> {
    let LandingWorktree {
        checkout,
        path,
        branch,
    } = worktree.clone();
    // A Claude Code session locks the worktree it works in; unlocking fails only without a lock.
    let _ = git
        .run(&checkout, &["worktree", "unlock", &path.to_string_lossy()])
        .await;
    let registration = PathBuf::from(git.run(&path, &["rev-parse", "--absolute-git-dir"]).await?);
    let registrations = git.common_directory(&checkout).await?.join("worktrees");
    if !registration
        .parent()
        .is_some_and(|parent| same(parent, &registrations))
    {
        return Err(WorktreeRemovalError::Foreign {
            worktree: path,
            checkout,
        });
    }
    let emptied = path.clone();
    let checkout_for_files = checkout.clone();
    let interrupted = path.clone();
    blocking(
        move || {
            move_artifacts(&emptied, &checkout_for_files, &artifacts)?;
            remove_emptied_siblings(&checkout_for_files, &emptied);
            empty(&emptied).map_err(|source| WorktreeRemovalError::Filesystem {
                action: "emptying",
                path: emptied.clone(),
                source,
            })?;
            std::fs::remove_dir_all(&registration).map_err(|source| {
                WorktreeRemovalError::Filesystem {
                    action: "removing the worktree registration",
                    path: registration.clone(),
                    source,
                }
            })
        },
        |source| WorktreeRemovalError::Filesystem {
            action: "emptying",
            path: interrupted,
            source,
        },
    )
    .await?;
    delete_branch(git, &checkout, &branch).await
}

/// Deletes a branch main already contains; `-d` refuses one it does not.
pub(crate) async fn delete_branch(
    git: Git,
    checkout: &Path,
    branch: &str,
) -> Result<(), WorktreeRemovalError> {
    if git.branch_exists(checkout, branch).await? {
        git.run(checkout, &["branch", "--quiet", "-d", branch])
            .await?;
    }
    Ok(())
}

fn move_artifacts(
    worktree: &Path,
    checkout: &Path,
    artifacts: &[PathBuf],
) -> Result<(), WorktreeRemovalError> {
    let source_root = worktree.join(ARTIFACTS_DIRECTORY);
    let target_root = checkout.join(ARTIFACTS_DIRECTORY);
    for relative in artifacts {
        let source = source_root.join(relative);
        let target = target_root.join(relative);
        let failed = |action, source| WorktreeRemovalError::Filesystem {
            action,
            path: target.clone(),
            source,
        };
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|error| failed("creating", error))?;
        }
        if std::fs::rename(&source, &target).is_err() {
            // Another filesystem: copy, then drop the original with the rest of the worktree.
            std::fs::copy(&source, &target).map_err(|error| failed("copying to", error))?;
        }
    }
    Ok(())
}

/// Removes the empty folders that earlier landings left beside the checkout, as
/// `<checkout>.<branch>` or `<checkout>.worktrees/<branch>`; a folder that holds anything stays.
fn remove_emptied_siblings(checkout: &Path, current: &Path) {
    let (Some(parent), Some(name)) = (checkout.parent(), checkout.file_name()) else {
        return;
    };
    let prefix = format!("{}.", name.to_string_lossy());
    let nested = checkout.with_file_name(format!("{prefix}worktrees"));
    for folder in [parent, nested.as_path()] {
        let Ok(entries) = std::fs::read_dir(folder) else {
            continue;
        };
        for entry in entries.take(DIRECTORY_ENTRIES_MAX).flatten() {
            let path = entry.path();
            let sibling =
                folder == nested || entry.file_name().to_string_lossy().starts_with(&prefix);
            if sibling
                && path != current
                && path != nested
                && entry.file_type().is_ok_and(|kind| kind.is_dir())
            {
                // Only an empty folder can be removed this way.
                let _ = std::fs::remove_dir(&path);
            }
        }
    }
}

fn empty(folder: &Path) -> io::Result<()> {
    for entry in std::fs::read_dir(folder)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            std::fs::remove_dir_all(entry.path())?;
        } else {
            std::fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}

/// Runs filesystem work off the async workers; `interrupted` describes a panic in it.
async fn blocking<T: Send + 'static, E: Send + 'static>(
    work: impl FnOnce() -> Result<T, E> + Send + 'static,
    interrupted: impl FnOnce(io::Error) -> E,
) -> Result<T, E> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| interrupted(io::Error::other(error)))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_empty_folders_left_by_earlier_landings_are_removed() {
        let root = tempfile::tempdir().unwrap();
        let checkout = root.path().join("alpha");
        let folder = |name: &str| {
            let path = root.path().join(name);
            std::fs::create_dir_all(&path).unwrap();
            path
        };
        folder("alpha");
        let current = folder("alpha.alp3");
        let earlier = folder("alpha.alp1");
        let reused = folder("alpha.alp2");
        std::fs::write(reused.join("file"), "kept").unwrap();
        let nested_earlier = folder("alpha.worktrees/alp0");
        let unrelated = folder("beta.alp1");

        remove_emptied_siblings(&checkout, &current);

        for (path, kept) in [
            (&current, true),
            (&earlier, false),
            (&reused, true),
            (&nested_earlier, false),
            (&unrelated, true),
        ] {
            assert_eq!(path.exists(), kept, "{}", path.display());
        }
    }

    #[test]
    fn artifact_files_are_listed_relative_to_their_folder_and_clashes_found() {
        let root = tempfile::tempdir().unwrap();
        let artifacts = root.path().join("worktree/.artifacts");
        std::fs::create_dir_all(artifacts.join("topic/deep")).unwrap();
        std::fs::write(artifacts.join("topic/plan.md"), "").unwrap();
        std::fs::write(artifacts.join("topic/deep/run.log"), "").unwrap();
        let files = artifact_files(&artifacts).unwrap();
        assert_eq!(
            files,
            [
                PathBuf::from("topic/deep/run.log"),
                PathBuf::from("topic/plan.md")
            ]
        );

        let checkout = root.path().join("checkout");
        std::fs::create_dir_all(checkout.join(".artifacts/topic")).unwrap();
        std::fs::write(checkout.join(".artifacts/topic/plan.md"), "").unwrap();
        assert_eq!(
            artifact_clashes(&checkout, &files),
            [PathBuf::from("topic/plan.md")]
        );
    }
}
