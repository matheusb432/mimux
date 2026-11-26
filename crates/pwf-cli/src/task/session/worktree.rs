//! Creates the session worktree on this host, where the agent runs.

use std::{
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
    process::{Output, Stdio},
    time::Duration,
};

use pwf_client::pb;

use super::process_tree;

/// Long enough to check out a large repository, short enough that a hung Git surfaces.
const GIT_DURATION_MAX: Duration = Duration::from_mins(5);

/// What `git worktree add` writes to the worktree's `locked` file until it finishes. Git translates
/// this word, which is why [`Git::output`] asks for its untranslated messages.
const UNFINISHED_WORKTREE_LOCK_REASON: &str = "initializing";

#[derive(Debug, thiserror::Error)]
pub(super) enum SessionWorktreeError {
    #[error("the server planned a worktree without a checkout, path, or branch")]
    Incomplete,
    #[error("`git {arguments}` failed in {}: {message}", directory.display())]
    Git {
        arguments: String,
        directory: PathBuf,
        message: String,
    },
    #[error("could not run git: {0}")]
    GitUnavailable(#[source] io::Error),
    #[error("`git {arguments}` did not finish in {} within {} seconds", directory.display(), duration_max.as_secs())]
    GitTimedOut {
        arguments: String,
        directory: PathBuf,
        duration_max: Duration,
    },
    #[error("{} exists but is not a worktree of {}", path.display(), checkout.display())]
    ForeignDirectory { path: PathBuf, checkout: PathBuf },
    #[error(
        "{path} is a worktree whose creation never finished, so it may be incomplete; remove it with `git -C {checkout} worktree remove --force --force {path}` and start the session again",
        path = path.display(),
        checkout = checkout.display()
    )]
    UnfinishedWorktree { path: PathBuf, checkout: PathBuf },
}

/// A reused worktree that is not on the branch the session planned and told the agent about.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct ReusedWorktreeOnOtherBranch {
    path: PathBuf,
    planned_branch: String,
    current_branch: Option<String>,
}

impl std::fmt::Display for ReusedWorktreeOnOtherBranch {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "the existing worktree {} is on {}, not the planned branch {}",
            self.path.display(),
            self.current_branch.as_deref().map_or_else(
                || "a detached HEAD".to_string(),
                |branch| format!("branch {branch}")
            ),
            self.planned_branch
        )
    }
}

/// A worktree the server planned beside the project's checkout.
#[derive(Debug)]
pub(super) struct SessionWorktree {
    checkout: PathBuf,
    path: PathBuf,
    branch: String,
}

impl TryFrom<&pb::SessionWorktree> for SessionWorktree {
    type Error = SessionWorktreeError;

    fn try_from(worktree: &pb::SessionWorktree) -> Result<Self, Self::Error> {
        if worktree.checkout.is_empty() || worktree.path.is_empty() || worktree.branch.is_empty() {
            return Err(SessionWorktreeError::Incomplete);
        }
        Ok(Self {
            checkout: worktree.checkout.clone().into(),
            path: worktree.path.clone().into(),
            branch: worktree.branch.clone(),
        })
    }
}

impl SessionWorktree {
    /// Creates the worktree and its branch from the checkout's `HEAD`, checks out an existing
    /// branch, or reuses an existing worktree of the same repository, returning what the user
    /// should know about a reused one.
    pub(super) async fn ensure(
        &self,
        git: &Git,
    ) -> Result<Option<ReusedWorktreeOnOtherBranch>, SessionWorktreeError> {
        if self.path.exists() {
            return self.ensure_reusable(git).await;
        }
        let Err(error) = self.add(git).await else {
            return Ok(None);
        };
        if !matches!(error, SessionWorktreeError::Git { .. })
            || !git
                .registers_missing_worktree(&self.checkout, &self.path)
                .await
        {
            return Err(error);
        }
        // A worktree deleted by hand stays registered and blocks `add`, which may already have
        // created the branch, so the retry looks for the branch again. `prune` is not used because
        // it would also drop every other worktree whose directory is merely absent right now.
        let path = self.path.to_string_lossy();
        git.run(&self.checkout, &["worktree", "remove", "--force", &path])
            .await?;
        self.add(git).await.map(|()| None)
    }

    async fn ensure_reusable(
        &self,
        git: &Git,
    ) -> Result<Option<ReusedWorktreeOnOtherBranch>, SessionWorktreeError> {
        let repository = git.common_directory(&self.checkout).await?;
        match git.common_directory(&self.path).await {
            Ok(common_directory) if common_directory == repository => {}
            Ok(_) | Err(SessionWorktreeError::Git { .. }) => {
                return Err(SessionWorktreeError::ForeignDirectory {
                    path: self.path.clone(),
                    checkout: self.checkout.clone(),
                });
            }
            Err(error) => return Err(error),
        }
        if git.worktree_is_unfinished(&self.path).await? {
            return Err(SessionWorktreeError::UnfinishedWorktree {
                path: self.path.clone(),
                checkout: self.checkout.clone(),
            });
        }
        let current_branch = git.current_branch(&self.path).await?;
        Ok(
            (current_branch.as_deref() != Some(self.branch.as_str())).then(|| {
                ReusedWorktreeOnOtherBranch {
                    path: self.path.clone(),
                    planned_branch: self.branch.clone(),
                    current_branch,
                }
            }),
        )
    }

    async fn add(&self, git: &Git) -> Result<(), SessionWorktreeError> {
        let path = self.path.to_string_lossy();
        if git.branch_exists(&self.checkout, &self.branch).await? {
            git.run(&self.checkout, &["worktree", "add", &path, &self.branch])
                .await?;
        } else {
            git.run(
                &self.checkout,
                &["worktree", "add", "-b", &self.branch, &path, "HEAD"],
            )
            .await?;
        }
        Ok(())
    }
}

/// Runs Git with this process's environment and stops it, with everything it started, at its time
/// limit.
pub(super) struct Git {
    program: OsString,
    duration_max: Duration,
}

impl Default for Git {
    fn default() -> Self {
        Self {
            program: "git".into(),
            duration_max: GIT_DURATION_MAX,
        }
    }
}

impl Git {
    async fn output(
        &self,
        directory: &Path,
        arguments: &[&str],
    ) -> Result<Output, SessionWorktreeError> {
        let mut command = std::process::Command::new(&self.program);
        command
            .arg("-C")
            .arg(directory)
            .args(arguments)
            .env("LANGUAGE", "en")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        // `git worktree add` leaves the checkout to a child, which killing Git alone would orphan.
        process_tree::lead_process_group(&mut command);
        let mut child = tokio::process::Command::from(command)
            .kill_on_drop(true)
            .spawn()
            .map_err(SessionWorktreeError::GitUnavailable)?;
        let process_id = child.id();
        let finished = tokio::time::timeout(
            self.duration_max,
            process_tree::wait_with_output(&mut child),
        )
        .await;
        let Ok(output) = finished else {
            process_tree::terminate(&mut child, process_id, process_tree::TERMINATION_GRACE).await;
            return Err(SessionWorktreeError::GitTimedOut {
                arguments: arguments.join(" "),
                directory: directory.to_path_buf(),
                duration_max: self.duration_max,
            });
        };
        output.map_err(SessionWorktreeError::GitUnavailable)
    }

    /// Returns standard output without its final newline; anything else is part of a path.
    async fn run(
        &self,
        directory: &Path,
        arguments: &[&str],
    ) -> Result<String, SessionWorktreeError> {
        let output = self.output(directory, arguments).await?;
        if !output.status.success() {
            return Err(git_failure(directory, arguments, &output));
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        Ok(stdout.strip_suffix('\n').unwrap_or(&stdout).to_string())
    }

    /// `show-ref --verify` exits 1 for an absent reference; any other failure is not an answer.
    async fn branch_exists(
        &self,
        checkout: &Path,
        branch: &str,
    ) -> Result<bool, SessionWorktreeError> {
        let reference = format!("refs/heads/{branch}");
        let arguments = ["show-ref", "--verify", "--quiet", &reference];
        let output = self.output(checkout, &arguments).await?;
        match output.status.code() {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            _ => Err(git_failure(checkout, &arguments, &output)),
        }
    }

    async fn common_directory(&self, directory: &Path) -> Result<PathBuf, SessionWorktreeError> {
        let common = PathBuf::from(
            self.run(
                directory,
                &["rev-parse", "--path-format=absolute", "--git-common-dir"],
            )
            .await?,
        );
        Ok(fs::canonicalize(&common).unwrap_or(common))
    }

    /// `git worktree add` holds this lock until it finishes, and being killed leaves it behind.
    async fn worktree_is_unfinished(&self, worktree: &Path) -> Result<bool, SessionWorktreeError> {
        let locked = self
            .run(
                worktree,
                &[
                    "rev-parse",
                    "--path-format=absolute",
                    "--git-path",
                    "locked",
                ],
            )
            .await?;
        Ok(fs::read_to_string(locked)
            .is_ok_and(|reason| reason.trim() == UNFINISHED_WORKTREE_LOCK_REASON))
    }

    /// `symbolic-ref --quiet` exits 1 for a detached `HEAD`; any other failure is not an answer.
    async fn current_branch(
        &self,
        worktree: &Path,
    ) -> Result<Option<String>, SessionWorktreeError> {
        let arguments = ["symbolic-ref", "--quiet", "--short", "HEAD"];
        let output = self.output(worktree, &arguments).await?;
        match output.status.code() {
            Some(0) => Ok(Some(
                String::from_utf8_lossy(&output.stdout)
                    .trim_end()
                    .to_string(),
            )),
            Some(1) => Ok(None),
            _ => Err(git_failure(worktree, &arguments, &output)),
        }
    }

    /// Whether `worktree` is absent from disk but still registered in `checkout`. Unable to tell
    /// means no, so that the failure that prompted this question is the one reported.
    async fn registers_missing_worktree(&self, checkout: &Path, worktree: &Path) -> bool {
        !worktree.exists()
            && self
                .run(checkout, &["worktree", "list", "--porcelain"])
                .await
                .is_ok_and(|listing| {
                    listing.lines().any(|line| {
                        line.strip_prefix("worktree ")
                            .is_some_and(|listed| Path::new(listed) == worktree)
                    })
                })
    }
}

fn git_failure(directory: &Path, arguments: &[&str], output: &Output) -> SessionWorktreeError {
    SessionWorktreeError::Git {
        arguments: arguments.join(" "),
        directory: directory.to_path_buf(),
        message: String::from_utf8_lossy(&output.stderr).trim().to_string(),
    }
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;

    use super::*;

    struct Fixture {
        directory: tempfile::TempDir,
        checkout: PathBuf,
    }

    impl Fixture {
        fn new() -> Self {
            let directory = tempfile::tempdir().unwrap();
            let checkout = directory.path().join("app");
            fs::create_dir_all(checkout.join(".git")).unwrap();
            Self {
                directory,
                checkout,
            }
        }

        /// Writes a Git that logs every invocation and answers the queries `ensure` makes.
        fn git(&self, branch_exists: bool, worktree_common: &Path) -> Git {
            let program = self.directory.path().join("git");
            let script = format!(
                r#"#!/bin/sh
printf '%s\n' "$*" >> '{log}'
case "$3 $4" in
  "rev-parse --path-format=absolute")
    if [ "$5" = --git-path ]; then printf '%s\n' '{checkout}/no-such-lock';
    elif [ "$2" = '{checkout}' ]; then printf '%s\n' '{checkout}/.git'; else printf '%s\n' '{worktree_common}'; fi ;;
  "show-ref --verify") {branch_exists} ;;
  "symbolic-ref --quiet") printf 'pwf218\n' ;;
  "worktree add") if [ "$5" = -b ]; then mkdir -p "$7"; else mkdir -p "$5"; fi ;;
esac
"#,
                log = self.log_path().display(),
                checkout = self.checkout.display(),
                worktree_common = worktree_common.display(),
                branch_exists = branch_exists,
            );
            fs::write(&program, script).unwrap();
            fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
            Git {
                program: program.into(),
                duration_max: GIT_DURATION_MAX,
            }
        }

        /// Writes a Git that logs every invocation and then runs `body`, whose arguments are Git's.
        fn scripted_git(&self, body: &str) -> Git {
            let program = self.directory.path().join("scripted-git");
            let script = format!(
                "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{log}'\n{body}\n",
                log = self.log_path().display(),
            );
            fs::write(&program, script).unwrap();
            fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
            Git {
                program: program.into(),
                duration_max: GIT_DURATION_MAX,
            }
        }

        fn log_path(&self) -> PathBuf {
            self.directory.path().join("git.log")
        }

        fn git_calls(&self) -> Vec<String> {
            fs::read_to_string(self.log_path())
                .unwrap_or_default()
                .lines()
                .map(str::to_string)
                .collect()
        }

        fn worktree(&self) -> SessionWorktree {
            SessionWorktree {
                checkout: self.checkout.clone(),
                path: self.directory.path().join("app.pwf218"),
                branch: "pwf218".to_string(),
            }
        }
    }

    #[tokio::test]
    async fn new_worktrees_branch_from_head_and_existing_branches_are_checked_out() {
        let fixture = Fixture::new();
        let worktree = fixture.worktree();
        let common = fixture.checkout.join(".git");
        worktree.ensure(&fixture.git(false, &common)).await.unwrap();
        assert!(worktree.path.is_dir());
        assert_eq!(
            fixture.git_calls().last().unwrap(),
            &format!(
                "-C {} worktree add -b pwf218 {} HEAD",
                fixture.checkout.display(),
                worktree.path.display()
            )
        );

        fs::remove_dir(&worktree.path).unwrap();
        worktree.ensure(&fixture.git(true, &common)).await.unwrap();
        assert_eq!(
            fixture.git_calls().last().unwrap(),
            &format!(
                "-C {} worktree add {} pwf218",
                fixture.checkout.display(),
                worktree.path.display()
            )
        );
    }

    #[tokio::test]
    async fn existing_paths_are_reused_only_when_they_share_the_repository() {
        let fixture = Fixture::new();
        let worktree = fixture.worktree();
        fs::create_dir_all(&worktree.path).unwrap();
        worktree
            .ensure(&fixture.git(false, &fixture.checkout.join(".git")))
            .await
            .unwrap();
        assert!(
            !fixture
                .git_calls()
                .iter()
                .any(|call| call.contains("worktree add"))
        );

        let foreign = fixture.directory.path().join("other/.git");
        fs::create_dir_all(&foreign).unwrap();
        let error = worktree
            .ensure(&fixture.git(false, &foreign))
            .await
            .unwrap_err();
        assert!(matches!(
            error,
            SessionWorktreeError::ForeignDirectory { .. }
        ));
    }

    #[tokio::test]
    async fn an_existing_directory_outside_any_repository_is_foreign() {
        let fixture = Fixture::new();
        let worktree = fixture.worktree();
        fs::create_dir_all(&worktree.path).unwrap();
        let git = fixture.scripted_git(&format!(
            r#"if [ "$2" = '{checkout}' ]; then printf '%s\n' '{checkout}/.git'; else
  echo 'fatal: not a git repository' >&2; exit 128; fi"#,
            checkout = fixture.checkout.display(),
        ));

        let error = worktree.ensure(&git).await.unwrap_err();

        assert!(
            matches!(error, SessionWorktreeError::ForeignDirectory { .. }),
            "{error:?}"
        );
    }

    #[tokio::test]
    async fn a_worktree_deleted_by_hand_loses_its_registration_and_is_added_again() {
        let fixture = Fixture::new();
        let worktree = fixture.worktree();
        let removed = fixture.directory.path().join("removed");
        let git = fixture.scripted_git(&format!(
            r#"case "$3 $4" in
  "show-ref --verify") [ -e '{removed}' ] ;;
  "worktree list") printf 'worktree {path}\n' ;;
  "worktree remove") : > '{removed}' ;;
  "worktree add")
    [ -e '{removed}' ] || {{ echo 'fatal: missing but already registered worktree' >&2; exit 128; }}
    mkdir -p "$5" ;;
esac"#,
            removed = removed.display(),
            path = worktree.path.display(),
        ));

        worktree.ensure(&git).await.unwrap();

        assert!(worktree.path.is_dir());
        let calls = fixture.git_calls();
        assert!(
            calls.contains(&format!(
                "-C {} worktree remove --force {}",
                fixture.checkout.display(),
                worktree.path.display()
            )),
            "{calls:?}"
        );
        assert_eq!(
            calls.last().unwrap(),
            &format!(
                "-C {} worktree add {} pwf218",
                fixture.checkout.display(),
                worktree.path.display()
            ),
            "the retry must check out the branch the failed attempt could have left behind"
        );
    }

    #[tokio::test]
    async fn a_failed_add_of_an_unregistered_worktree_surfaces_without_touching_registrations() {
        let fixture = Fixture::new();
        let git = fixture.scripted_git(&format!(
            r#"case "$3 $4" in
  "show-ref --verify") exit 1 ;;
  "worktree list") printf 'worktree {checkout}\n' ;;
  "worktree add") echo 'fatal: cannot add' >&2; exit 128 ;;
esac"#,
            checkout = fixture.checkout.display(),
        ));

        let error = fixture.worktree().ensure(&git).await.unwrap_err();

        assert!(error.to_string().contains("cannot add"), "{error}");
        let calls = fixture.git_calls();
        assert_eq!(
            calls
                .iter()
                .filter(|call| call.contains("worktree add"))
                .count(),
            1,
            "{calls:?}"
        );
        assert!(
            !calls
                .iter()
                .any(|call| call.contains("worktree prune") || call.contains("worktree remove")),
            "{calls:?}"
        );
    }

    #[tokio::test]
    async fn only_exit_one_from_show_ref_means_the_branch_is_absent() {
        let fixture = Fixture::new();
        let git = fixture.scripted_git(
            r#"case "$3 $4" in
  "show-ref --verify") echo 'fatal: not a git repository' >&2; exit 128 ;;
esac"#,
        );

        let error = git
            .branch_exists(&fixture.checkout, "pwf218")
            .await
            .unwrap_err();

        assert!(
            error.to_string().contains("not a git repository"),
            "{error}"
        );
    }

    #[tokio::test]
    async fn only_the_final_newline_is_stripped_from_git_output() {
        let fixture = Fixture::new();
        let git = fixture.scripted_git(r"printf ' /a path \n\n'");

        assert_eq!(
            git.run(&fixture.checkout, &["rev-parse"]).await.unwrap(),
            " /a path \n"
        );
    }

    #[tokio::test]
    async fn a_hung_git_is_stopped_at_its_time_limit_with_everything_it_started() {
        let fixture = Fixture::new();
        let program = fixture.directory.path().join("hung-git");
        let child_id_path = fixture.directory.path().join("child-id");
        fs::write(
            &program,
            format!(
                "#!/bin/sh\nsleep 30 &\nprintf '%s' \"$!\" > '{}'\nwait\n",
                child_id_path.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        let git = Git {
            program: program.into(),
            duration_max: Duration::from_millis(500),
        };

        let error = fixture.worktree().ensure(&git).await.unwrap_err();

        assert!(
            matches!(error, SessionWorktreeError::GitTimedOut { .. }),
            "{error:?}"
        );
        assert_process_stops(&child_id_path).await;
    }

    /// An orphan's new parent may take a moment to reap it.
    async fn assert_process_stops(process_id_path: &Path) {
        let process_id = fs::read_to_string(process_id_path)
            .unwrap()
            .trim()
            .parse::<libc::pid_t>()
            .unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        // SAFETY: `kill` takes plain integers, and signal 0 only checks that the process exists.
        while unsafe { libc::kill(process_id, 0) } == 0 {
            assert!(
                std::time::Instant::now() < deadline,
                "process {process_id} is still running"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// A repository driven by the real Git, because these tests pin what it records on disk and
    /// how it behaves when killed, which a stub would only restate. Tests skip where Git is absent.
    struct RealRepository {
        directory: tempfile::TempDir,
        checkout: PathBuf,
        program: PathBuf,
    }

    impl RealRepository {
        fn new() -> Option<Self> {
            if std::process::Command::new("git")
                .arg("--version")
                .output()
                .is_err()
            {
                eprintln!("skipping: git is unavailable");
                return None;
            }
            let directory = tempfile::tempdir().unwrap();
            let root = directory.path().canonicalize().unwrap();
            let checkout = root.join("app");
            fs::create_dir_all(&checkout).unwrap();
            let program = root.join("isolated-git");
            fs::write(
                &program,
                "#!/bin/sh\nGIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1 exec git \"$@\"\n",
            )
            .unwrap();
            fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
            let repository = Self {
                directory,
                checkout,
                program,
            };
            repository.run(&["init", "-q", "-b", "main"]);
            repository.run(&["config", "user.name", "pwf test"]);
            repository.run(&["config", "user.email", "test@example.invalid"]);
            fs::write(repository.checkout.join("tracked"), "content").unwrap();
            repository.run(&["add", "."]);
            repository.run(&["commit", "-q", "-m", "initial"]);
            Some(repository)
        }

        fn git(&self) -> Git {
            Git {
                program: self.program.clone().into(),
                duration_max: GIT_DURATION_MAX,
            }
        }

        fn command(&self, arguments: &[&str]) -> std::process::Command {
            let mut command = std::process::Command::new(&self.program);
            command.arg("-C").arg(&self.checkout).args(arguments);
            command
        }

        fn run(&self, arguments: &[&str]) -> String {
            let output = self.command(arguments).output().unwrap();
            assert!(output.status.success(), "{arguments:?}: {output:?}");
            String::from_utf8(output.stdout).unwrap()
        }

        fn worktree(&self, branch: &str) -> SessionWorktree {
            SessionWorktree {
                checkout: self.checkout.clone(),
                path: self.checkout.with_file_name(format!("app.{branch}")),
                branch: branch.to_string(),
            }
        }

        /// Makes checking out `tracked` hang, recording the process ID of what hangs.
        fn hang_checkouts(&self) -> PathBuf {
            let process_id_path = self.directory.path().join("smudge-id");
            fs::write(
                self.checkout.join(".gitattributes"),
                "tracked filter=hang\n",
            )
            .unwrap();
            self.run(&["add", "."]);
            self.run(&["commit", "-q", "-m", "filter"]);
            self.run(&[
                "config",
                "filter.hang.smudge",
                &format!(
                    "cat > /dev/null; echo $$ > '{}'; exec sleep 30",
                    process_id_path.display()
                ),
            ]);
            process_id_path
        }

        fn stop_hanging_checkouts(&self) {
            self.run(&["config", "--unset", "filter.hang.smudge"]);
        }

        /// Installs a post-checkout hook that leaves a process holding Git's output pipes,
        /// recording its process ID.
        fn background_post_checkout(&self) -> PathBuf {
            let process_id_path = self.directory.path().join("hook-child-id");
            let hook = self.checkout.join(".git/hooks/post-checkout");
            fs::create_dir_all(hook.parent().unwrap()).unwrap();
            fs::write(
                &hook,
                format!(
                    "#!/bin/sh\nsleep 30 &\nprintf '%s' \"$!\" > '{}'\n",
                    process_id_path.display()
                ),
            )
            .unwrap();
            fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
            process_id_path
        }
    }

    #[tokio::test]
    async fn real_git_adds_a_worktree_and_reports_a_reused_one_on_another_branch() {
        let Some(repository) = RealRepository::new() else {
            return;
        };
        let git = repository.git();
        let worktree = repository.worktree("pwf218");

        assert_eq!(worktree.ensure(&git).await.unwrap(), None);
        assert_eq!(
            fs::read_to_string(worktree.path.join("tracked")).unwrap(),
            "content"
        );
        assert_eq!(worktree.ensure(&git).await.unwrap(), None);

        let path = worktree.path.to_str().unwrap();
        repository.run(&["-C", path, "checkout", "-q", "-b", "other"]);
        let reused = worktree.ensure(&git).await.unwrap().unwrap();
        assert_eq!(reused.current_branch.as_deref(), Some("other"));
        assert!(reused.to_string().contains("branch other"), "{reused}");

        repository.run(&["-C", path, "checkout", "-q", "--detach"]);
        let reused = worktree.ensure(&git).await.unwrap().unwrap();
        assert_eq!(reused.current_branch, None);
        assert!(reused.to_string().contains("detached HEAD"), "{reused}");
    }

    #[tokio::test]
    async fn real_git_recovery_clears_only_the_stale_registration_of_the_planned_worktree() {
        let Some(repository) = RealRepository::new() else {
            return;
        };
        let git = repository.git();
        let planned = repository.worktree("planned");
        let unmounted = repository.worktree("unmounted");
        planned.ensure(&git).await.unwrap();
        unmounted.ensure(&git).await.unwrap();
        fs::remove_dir_all(&planned.path).unwrap();
        fs::remove_dir_all(&unmounted.path).unwrap();

        assert_eq!(planned.ensure(&git).await.unwrap(), None);

        assert_eq!(
            fs::read_to_string(planned.path.join("tracked")).unwrap(),
            "content"
        );
        let listing = repository.run(&["worktree", "list", "--porcelain"]);
        assert!(
            listing.contains(&format!("worktree {}\n", unmounted.path.display())),
            "another absent worktree must stay registered: {listing}"
        );
    }

    #[tokio::test]
    async fn real_git_refuses_a_worktree_left_by_a_killed_add_until_the_reported_removal() {
        use std::os::unix::process::CommandExt as _;

        let Some(repository) = RealRepository::new() else {
            return;
        };
        let smudge_id_path = repository.hang_checkouts();
        let worktree = repository.worktree("pwf218");
        let path = worktree.path.to_str().unwrap();
        let mut killed_add = repository.command(&["worktree", "add", "-b", "pwf218", path, "HEAD"]);
        let mut killed_add = killed_add
            .stderr(Stdio::null())
            .stdout(Stdio::null())
            .process_group(0)
            .spawn()
            .unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        while !smudge_id_path.exists() {
            assert!(
                std::time::Instant::now() < deadline,
                "the checkout never hung"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let group = libc::pid_t::try_from(killed_add.id()).unwrap();
        // SAFETY: `kill` takes plain integers. The negative ID names the group this test started.
        assert_eq!(unsafe { libc::kill(-group, libc::SIGKILL) }, 0);
        killed_add.wait().unwrap();

        let error = worktree.ensure(&repository.git()).await.unwrap_err();

        assert!(
            matches!(error, SessionWorktreeError::UnfinishedWorktree { .. }),
            "{error:?}"
        );
        repository.stop_hanging_checkouts();
        repository.run(&["worktree", "remove", "--force", "--force", path]);
        assert!(
            error
                .to_string()
                .contains("worktree remove --force --force")
        );
        assert_eq!(worktree.ensure(&repository.git()).await.unwrap(), None);
        assert_eq!(
            fs::read_to_string(worktree.path.join("tracked")).unwrap(),
            "content"
        );
    }

    #[tokio::test]
    async fn real_git_timing_out_stops_the_checkout_and_leaves_no_worktree_behind() {
        let Some(repository) = RealRepository::new() else {
            return;
        };
        let smudge_id_path = repository.hang_checkouts();
        let worktree = repository.worktree("pwf218");
        let git = Git {
            duration_max: Duration::from_secs(5),
            ..repository.git()
        };

        let error = worktree.ensure(&git).await.unwrap_err();

        assert!(
            matches!(error, SessionWorktreeError::GitTimedOut { .. }),
            "{error:?}"
        );
        assert_process_stops(&smudge_id_path).await;
        assert!(
            !worktree.path.exists(),
            "TERM lets Git remove its partial worktree"
        );
        repository.stop_hanging_checkouts();
        assert_eq!(worktree.ensure(&repository.git()).await.unwrap(), None);
    }

    #[tokio::test]
    async fn real_git_finishes_when_a_hook_leaves_a_process_holding_its_output() {
        let Some(repository) = RealRepository::new() else {
            return;
        };
        let hook_child_id_path = repository.background_post_checkout();
        let worktree = repository.worktree("pwf218");
        let git = Git {
            duration_max: Duration::from_secs(10),
            ..repository.git()
        };
        let started = std::time::Instant::now();

        let ensured = worktree.ensure(&git).await;

        assert_eq!(ensured.unwrap(), None);
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "took {:?}",
            started.elapsed()
        );
        let hook_child = fs::read_to_string(hook_child_id_path)
            .unwrap()
            .parse::<libc::pid_t>()
            .unwrap();
        // SAFETY: `kill` takes plain integers; the hook's `sleep` belongs to this test.
        unsafe { libc::kill(hook_child, libc::SIGKILL) };
    }

    #[test]
    fn planned_worktrees_need_a_checkout_path_and_branch() {
        let planned = pb::SessionWorktree {
            path: "/src/app.app7".to_string(),
            branch: "app7".to_string(),
            checkout: "/src/app".to_string(),
            ..Default::default()
        };
        assert!(SessionWorktree::try_from(&planned).is_ok());
        let without_checkout = pb::SessionWorktree {
            checkout: String::new(),
            ..planned
        };
        assert!(matches!(
            SessionWorktree::try_from(&without_checkout),
            Err(SessionWorktreeError::Incomplete)
        ));
    }
}
