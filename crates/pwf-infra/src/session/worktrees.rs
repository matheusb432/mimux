//! Locates the Git checkouts that session worktrees are planned beside.

use std::{
    ffi::OsString,
    io,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use pwf_application::ports::project_worktree::ProjectWorktreeClient;
use tokio::process::Command;

const GIT_DURATION_MAX: Duration = Duration::from_secs(10);

#[derive(Debug, thiserror::Error)]
pub enum ProjectWorktreeError {
    #[error("`git {arguments}` failed in {}: {message}", directory.display())]
    Git {
        arguments: String,
        directory: PathBuf,
        message: String,
    },
    #[error("could not run git: {0}")]
    GitUnavailable(#[source] io::Error),
    #[error("`git {arguments}` did not finish in {} within {} seconds", directory.display(), GIT_DURATION_MAX.as_secs())]
    GitTimedOut {
        arguments: String,
        directory: PathBuf,
    },
    #[error("`git {arguments}` in {} printed a path that is not valid Unicode", directory.display())]
    NonUnicodeOutput {
        arguments: String,
        directory: PathBuf,
    },
}

/// Runs the server's own Git; the checkout lookup needs nothing from the requesting frontend.
#[derive(Clone, Debug)]
pub struct LocalProjectWorktrees {
    program: OsString,
    duration_max: Duration,
}

impl Default for LocalProjectWorktrees {
    fn default() -> Self {
        Self {
            program: "git".into(),
            duration_max: GIT_DURATION_MAX,
        }
    }
}

impl LocalProjectWorktrees {
    async fn git(
        &self,
        directory: &Path,
        arguments: &[&str],
    ) -> Result<String, ProjectWorktreeError> {
        let joined_arguments = || arguments.join(" ");
        let output = Command::new(&self.program)
            .arg("-C")
            .arg(directory)
            .args(arguments)
            .stdin(Stdio::null())
            .kill_on_drop(true)
            .output();
        let output = tokio::time::timeout(self.duration_max, output)
            .await
            .map_err(|_| ProjectWorktreeError::GitTimedOut {
                arguments: joined_arguments(),
                directory: directory.to_path_buf(),
            })?
            .map_err(ProjectWorktreeError::GitUnavailable)?;
        if !output.status.success() {
            return Err(ProjectWorktreeError::Git {
                arguments: joined_arguments(),
                directory: directory.to_path_buf(),
                message: String::from_utf8_lossy(&output.stderr).trim().to_string(),
            });
        }
        let stdout = String::from_utf8(output.stdout).map_err(|_| {
            ProjectWorktreeError::NonUnicodeOutput {
                arguments: joined_arguments(),
                directory: directory.to_path_buf(),
            }
        })?;
        Ok(stdout_line(stdout))
    }
}

/// Git ends its answer with one newline; any other whitespace belongs to the path it printed.
fn stdout_line(mut stdout: String) -> String {
    if stdout.ends_with('\n') {
        stdout.pop();
        if stdout.ends_with('\r') {
            stdout.pop();
        }
    }
    stdout
}

impl ProjectWorktreeClient for LocalProjectWorktrees {
    type Error = ProjectWorktreeError;

    async fn checkout_root(&self, directory: &Path) -> Result<PathBuf, Self::Error> {
        self.git(directory, &["rev-parse", "--show-toplevel"])
            .await
            .map(PathBuf::from)
    }
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use std::{fs, os::unix::fs::PermissionsExt as _};

    use super::*;

    fn stub_git(directory: &Path, script: &str) -> OsString {
        let program = directory.join("git");
        fs::write(&program, format!("#!/bin/sh\n{script}\n")).unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        program.into_os_string()
    }

    #[tokio::test]
    async fn a_checkout_path_keeps_its_own_whitespace() {
        let directory = tempfile::tempdir().unwrap();
        let worktrees = LocalProjectWorktrees {
            program: stub_git(directory.path(), "printf ' /src/app \\n'"),
            duration_max: GIT_DURATION_MAX,
        };

        let root = worktrees.checkout_root(directory.path()).await.unwrap();

        assert_eq!(root, Path::new(" /src/app "));
    }

    #[tokio::test]
    async fn a_git_failure_reports_its_arguments_directory_and_stderr() {
        let directory = tempfile::tempdir().unwrap();
        let worktrees = LocalProjectWorktrees {
            program: stub_git(
                directory.path(),
                "echo 'not a git repository' >&2; exit 128",
            ),
            duration_max: GIT_DURATION_MAX,
        };

        let error = worktrees.checkout_root(directory.path()).await.unwrap_err();

        assert!(
            matches!(
                &error,
                ProjectWorktreeError::Git { arguments, directory: failed, message }
                    if arguments == "rev-parse --show-toplevel"
                        && failed == directory.path()
                        && message == "not a git repository"
            ),
            "{error:?}"
        );
    }

    #[tokio::test]
    async fn a_missing_git_is_reported_as_unavailable() {
        let directory = tempfile::tempdir().unwrap();
        let worktrees = LocalProjectWorktrees {
            program: directory.path().join("missing-git").into_os_string(),
            duration_max: GIT_DURATION_MAX,
        };

        let error = worktrees.checkout_root(directory.path()).await.unwrap_err();

        assert!(
            matches!(error, ProjectWorktreeError::GitUnavailable(_)),
            "{error:?}"
        );
    }

    #[tokio::test]
    async fn a_hung_git_is_killed_at_its_time_limit() {
        let directory = tempfile::tempdir().unwrap();
        let pid_file = directory.path().join("pid");
        let worktrees = LocalProjectWorktrees {
            program: stub_git(
                directory.path(),
                &format!("echo $$ > '{}'; exec sleep 30", pid_file.display()),
            ),
            duration_max: Duration::from_millis(500),
        };

        let error = worktrees.checkout_root(directory.path()).await.unwrap_err();

        assert!(
            matches!(error, ProjectWorktreeError::GitTimedOut { .. }),
            "{error:?}"
        );
        let pid = fs::read_to_string(&pid_file).unwrap();
        assert!(
            exits_soon(pid.trim()).await,
            "the timed-out git is still running"
        );
    }

    async fn exits_soon(pid: &str) -> bool {
        for _ in 0..100 {
            let alive = std::process::Command::new("kill")
                .args(["-0", pid])
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|status| status.success());
            if !alive {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        false
    }

    #[test]
    fn only_the_final_newline_is_stripped() {
        assert_eq!(stdout_line("/a \n\n".to_string()), "/a \n");
        assert_eq!(stdout_line("/a\r\n".to_string()), "/a");
        assert_eq!(stdout_line("/a".to_string()), "/a");
    }
}
