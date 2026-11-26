//! Runs the local Git commands land needs, each within a time limit.

use std::{
    collections::HashSet,
    fmt,
    path::{Path, PathBuf},
    time::Duration,
};

use crate::program::{Program, ProgramError, ProgramOutput};

/// Long enough for a fast-forward that checks out many files, short enough that a hung Git
/// surfaces.
const GIT_DURATION_MAX: Duration = Duration::from_mins(2);

/// The branch tasks land on.
pub(crate) const MAIN_BRANCH: &str = "main";
pub(crate) const MAIN_REFERENCE: &str = "refs/heads/main";

#[derive(Debug, thiserror::Error)]
pub enum GitError {
    #[error("`git {arguments}` failed in {}: {message}", directory.display())]
    Failed {
        arguments: String,
        directory: PathBuf,
        message: String,
    },
    #[error(transparent)]
    Program(#[from] ProgramError),
}

/// One file `git status --porcelain` reports; [`fmt::Display`] writes its status line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UncommittedFile {
    /// The two status letters, such as ` M` or `??`.
    pub status: String,
    /// The path from the checkout's root.
    pub path: String,
}

impl fmt::Display for UncommittedFile {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{} {}", self.status, self.path)
    }
}

/// One entry of `git worktree list`; the first is the main checkout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WorktreeEntry {
    pub path: PathBuf,
    /// The checked-out branch without `refs/heads/`, or `None` for a detached `HEAD`.
    pub branch: Option<String>,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Git;

impl Git {
    async fn output(self, directory: &Path, arguments: &[&str]) -> Result<ProgramOutput, GitError> {
        Ok(Program::new("git", GIT_DURATION_MAX)
            .arguments(["-C".as_ref(), directory.as_os_str()])
            .arguments(arguments)
            // Git translates its messages, which land quotes in its errors.
            .environment("LANGUAGE", "en")
            .environment("GIT_TERMINAL_PROMPT", "0")
            .run()
            .await?)
    }

    /// Returns standard output without its final newline.
    pub(crate) async fn run(
        self,
        directory: &Path,
        arguments: &[&str],
    ) -> Result<String, GitError> {
        let output = self.output(directory, arguments).await?;
        if !output.status.success() {
            return Err(failure(directory, arguments, &output));
        }
        Ok(output
            .stdout
            .strip_suffix('\n')
            .unwrap_or(&output.stdout)
            .to_string())
    }

    /// Answers a yes-or-no command such as `merge-base --is-ancestor`, which exits 1 for no; any
    /// other failure is not an answer.
    pub(crate) async fn holds(
        self,
        directory: &Path,
        arguments: &[&str],
    ) -> Result<bool, GitError> {
        let output = self.output(directory, arguments).await?;
        match output.status.code() {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            _ => Err(failure(directory, arguments, &output)),
        }
    }

    /// The checked-out branch, or `None` for a detached `HEAD`, for which `symbolic-ref --quiet`
    /// exits 1; any other failure is not an answer.
    pub(crate) async fn current_branch(self, directory: &Path) -> Result<Option<String>, GitError> {
        let arguments = ["symbolic-ref", "--quiet", "--short", "HEAD"];
        let output = self.output(directory, &arguments).await?;
        match output.status.code() {
            Some(0) => Ok(Some(output.stdout.trim_end().to_string())),
            Some(1) => Ok(None),
            _ => Err(failure(directory, &arguments, &output)),
        }
    }

    pub(crate) async fn worktrees(self, directory: &Path) -> Result<Vec<WorktreeEntry>, GitError> {
        let listed = self
            .run(directory, &["worktree", "list", "--porcelain", "-z"])
            .await?;
        Ok(parse_worktrees(&listed))
    }

    /// Changed files and untracked files that are not ignored, one `git status --porcelain` line
    /// each, an untracked folder as one line.
    pub(crate) async fn changes(self, directory: &Path) -> Result<Vec<String>, GitError> {
        let status = self
            .run(
                directory,
                &["status", "--porcelain", "--untracked-files=normal"],
            )
            .await?;
        Ok(status
            .lines()
            .filter(|line| !line.is_empty())
            .map(str::to_string)
            .collect())
    }

    /// Every changed file, staged or not, and every untracked file that is not ignored, each by
    /// its own path, so a rename shows as its two paths.
    pub(crate) async fn uncommitted_files(
        self,
        directory: &Path,
    ) -> Result<Vec<UncommittedFile>, GitError> {
        let status = self
            .run(
                directory,
                &[
                    "status",
                    "--porcelain",
                    "-z",
                    "--untracked-files=all",
                    "--no-renames",
                ],
            )
            .await?;
        Ok(parse_uncommitted_files(&status))
    }

    /// The files whose content differs between two commits, each by its own path, so a rename
    /// shows as its two paths.
    pub(crate) async fn changed_files(
        self,
        directory: &Path,
        from: &str,
        to: &str,
    ) -> Result<HashSet<String>, GitError> {
        let listed = self
            .run(
                directory,
                &["diff", "--name-only", "--no-renames", "-z", from, to],
            )
            .await?;
        Ok(listed
            .split('\0')
            .filter(|path| !path.is_empty())
            .map(str::to_string)
            .collect())
    }

    pub(crate) async fn commit(self, directory: &Path, revision: &str) -> Result<String, GitError> {
        self.run(
            directory,
            &["rev-parse", "--verify", "--end-of-options", revision],
        )
        .await
    }

    pub(crate) async fn is_ancestor(
        self,
        directory: &Path,
        ancestor: &str,
        descendant: &str,
    ) -> Result<bool, GitError> {
        self.holds(
            directory,
            &["merge-base", "--is-ancestor", ancestor, descendant],
        )
        .await
    }

    pub(crate) async fn branch_exists(
        self,
        directory: &Path,
        branch: &str,
    ) -> Result<bool, GitError> {
        let reference = format!("refs/heads/{branch}");
        self.holds(directory, &["show-ref", "--verify", "--quiet", &reference])
            .await
    }

    pub(crate) async fn common_directory(self, directory: &Path) -> Result<PathBuf, GitError> {
        self.run(
            directory,
            &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        )
        .await
        .map(PathBuf::from)
    }
}

fn failure(directory: &Path, arguments: &[&str], output: &ProgramOutput) -> GitError {
    GitError::Failed {
        arguments: arguments.join(" "),
        directory: directory.to_path_buf(),
        message: output.failure_reason(),
    }
}

/// Parses `git worktree list --porcelain -z`: NUL-terminated attribute lines, with an empty one
/// after each worktree.
fn parse_worktrees(listed: &str) -> Vec<WorktreeEntry> {
    let mut entries = Vec::new();
    let mut current: Option<WorktreeEntry> = None;
    for line in listed.split('\0') {
        if let Some(path) = line.strip_prefix("worktree ") {
            entries.extend(current.take());
            current = Some(WorktreeEntry {
                path: PathBuf::from(path),
                branch: None,
            });
        } else if let (Some(reference), Some(entry)) =
            (line.strip_prefix("branch "), current.as_mut())
        {
            entry.branch = reference.strip_prefix("refs/heads/").map(str::to_string);
        }
    }
    entries.extend(current);
    entries
}

/// Parses `git status --porcelain -z --no-renames`: a NUL-terminated `XY PATH` entry per file.
fn parse_uncommitted_files(listed: &str) -> Vec<UncommittedFile> {
    listed
        .split('\0')
        .filter_map(|entry| {
            let (status, path) = (entry.get(..2)?, entry.get(3..)?);
            (!path.is_empty()).then(|| UncommittedFile {
                status: status.to_string(),
                path: path.to_string(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_checkout_git_cannot_read_is_an_error_rather_than_a_detached_head() {
        let outside = tempfile::tempdir().unwrap();
        let error = Git
            .current_branch(&outside.path().join("missing"))
            .await
            .unwrap_err();
        assert!(matches!(error, GitError::Failed { .. }), "{error}");
    }

    #[test]
    fn worktree_lists_name_each_path_and_branch_in_order() {
        let listed = "worktree /src/alpha\0HEAD 1111\0branch refs/heads/main\0\0\
            worktree /src/alpha.alp1\0HEAD 2222\0branch refs/heads/alp1\0locked\0\0\
            worktree /src/alpha with space\0HEAD 3333\0detached\0\0";
        assert_eq!(
            parse_worktrees(listed),
            [
                WorktreeEntry {
                    path: "/src/alpha".into(),
                    branch: Some("main".into()),
                },
                WorktreeEntry {
                    path: "/src/alpha.alp1".into(),
                    branch: Some("alp1".into()),
                },
                WorktreeEntry {
                    path: "/src/alpha with space".into(),
                    branch: None,
                },
            ]
        );
    }
}
