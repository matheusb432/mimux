//! Delivers builds with the `git`, `ssh`, and `rsync` the `PATH` finds: Git reads and changes
//! checkouts, SSH reaches each other box through the alias named after it, and `rsync` over SSH
//! copies the built files.

mod elf;
mod platform_probe;
mod process;

use std::{
    ffi::OsStr,
    fmt::Write as _,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

use anyhow::Context as _;
use mimux_application::ports::{
    DeliverySource, DeliveryTargetError, DeliveryTargets, InstallBuild, InstallError,
};
use mimux_models::{
    MachineName, RemoteHost,
    build_delivery::{
        ArtifactPath, ArtifactRequirements, BUILD_DELIVERY_PREBUILT_ENVIRONMENT_VARIABLE,
        BUILD_DELIVERY_SOURCE_ENVIRONMENT_VARIABLE, BoxPlatform, CheckoutBranch, CommitId,
        Containment, DeliveryCheckout, InstallCommand, Machine,
    },
};

use self::process::{CapturedOutput, StreamedExit, exited_message, run_captured, run_streamed};
use crate::ssh::{SSH_FAILURE_EXIT_CODE, remote_command};

const INSTALLED_COMMIT_CONFIG_KEY: &str = "mimux.installedcommit";
const WORKTREE_NAME_PREFIX: &str = "delivery-";
/// Never prompt, and give up on an unreachable box quickly.
const SSH_OPTIONS: [&str; 4] = ["-o", "BatchMode=yes", "-o", "ConnectTimeout=5"];
/// The install gets its own connection and notices a vanished box within about 90 seconds.
const SSH_INSTALL_OPTIONS: [&str; 6] = [
    "-o",
    "ControlPath=none",
    "-o",
    "ServerAliveInterval=30",
    "-o",
    "ServerAliveCountMax=3",
];
const GIT_QUERY_TIMEOUT: Duration = Duration::from_secs(15);
const GIT_FETCH_TIMEOUT: Duration = Duration::from_mins(5);
const GIT_WORKTREE_TIMEOUT: Duration = Duration::from_mins(10);
const PLATFORM_PROBE_TIMEOUT: Duration = Duration::from_secs(15);
const ARTIFACT_SEND_TIMEOUT: Duration = Duration::from_mins(10);
const INSTALL_COMMAND_TIMEOUT: Duration = Duration::from_hours(1);
/// The other box stops the install command itself, since stopping `ssh` here leaves it running
/// there. Its bound and grace end before `INSTALL_COMMAND_TIMEOUT`, so it reports the stop before
/// this box gives up.
const INSTALL_COMMAND_TIMEOUT_REMOTE: Duration =
    INSTALL_COMMAND_TIMEOUT.saturating_sub(Duration::from_mins(1));
/// How long the install command has to exit after `TERM` before the other box kills it.
const INSTALL_COMMAND_KILL_GRACE_REMOTE: Duration = Duration::from_secs(10);
/// The status coreutils `timeout` exits with once it stopped its command.
const TIMEOUT_EXPIRED_EXIT_CODE: i32 = 124;
const WORKTREE_SUFFIX_BYTES: usize = 8;

/// Runs the install command in a directory, naming the delivering box and whether its build is in
/// place. Noninteractive SSH sessions may lack the user manager's runtime directory, which
/// installers that restart user services need.
fn remote_install_script() -> String {
    format!(
        r#"cd "$1" && export {BUILD_DELIVERY_SOURCE_ENVIRONMENT_VARIABLE}="$2" XDG_RUNTIME_DIR="${{XDG_RUNTIME_DIR:-/run/user/$(id -u)}}" && if [ -n "$3" ]; then export {BUILD_DELIVERY_PREBUILT_ENVIRONMENT_VARIABLE}=1; fi && shift 3 && exec "$@""#
    )
}

/// This box's checkout and build, read with `git`, the platform probe, and the files' ELF headers.
#[derive(Clone, Copy, Debug, Default)]
pub struct GitDeliverySource;

impl DeliverySource for GitDeliverySource {
    fn observe_checkout(&self, directory: &Path) -> anyhow::Result<Option<DeliveryCheckout>> {
        observe_checkout(&Location::Local, directory).map_err(target_error_into_anyhow)
    }

    fn is_file(&self, path: &Path) -> bool {
        path.is_file()
    }

    fn read_requirements(&self, paths: &[PathBuf]) -> anyhow::Result<ArtifactRequirements> {
        elf::read_requirements(paths)
    }

    fn observe_machine(&self) -> anyhow::Result<Machine> {
        observe_platform(&Location::Local, &[])
            .map(|platform| platform.machine)
            .map_err(target_error_into_anyhow)
    }

    fn containment(
        &self,
        root: &Path,
        commit: &CommitId,
        head: &CommitId,
    ) -> anyhow::Result<Containment> {
        let local = Location::Local;
        let commit_object = format!("{}^{{commit}}", commit.as_str());
        let known = local
            .git(root, &["cat-file", "-e", &commit_object], GIT_QUERY_TIMEOUT)
            .map_err(target_error_into_anyhow)?;
        if !known.status.success() {
            return Ok(Containment::Newer);
        }
        let ancestry = local
            .git(
                root,
                &[
                    "merge-base",
                    "--is-ancestor",
                    commit.as_str(),
                    head.as_str(),
                ],
                GIT_QUERY_TIMEOUT,
            )
            .map_err(target_error_into_anyhow)?;
        match ancestry.status.code() {
            Some(0) => Ok(Containment::Contained),
            Some(1) => Ok(Containment::Newer),
            _ => anyhow::bail!(
                "{}",
                exited_message("git merge-base", ancestry.status, &ancestry.stderr)
            ),
        }
    }
}

/// The other boxes, reached through their SSH aliases.
#[derive(Clone, Copy, Debug, Default)]
pub struct SshDeliveryTargets;

impl DeliveryTargets for SshDeliveryTargets {
    fn observe_checkout(
        &self,
        host: &RemoteHost,
        root: &Path,
    ) -> Result<Option<DeliveryCheckout>, DeliveryTargetError> {
        observe_checkout(&Location::Remote(host), root)
    }

    fn observe_platform(
        &self,
        host: &RemoteHost,
        requirements: &ArtifactRequirements,
    ) -> Result<BoxPlatform, DeliveryTargetError> {
        observe_platform(
            &Location::Remote(host),
            &platform_probe::probe_arguments(requirements),
        )
    }

    fn fetch(
        &self,
        host: &RemoteHost,
        root: &Path,
        source_box: &MachineName,
    ) -> Result<(), DeliveryTargetError> {
        let source_url = format!("{source_box}:{}", root.display());
        Location::Remote(host).git_success(
            root,
            &["fetch", "--no-tags", "--quiet", &source_url, "HEAD"],
            GIT_FETCH_TIMEOUT,
        )
    }

    fn fast_forward(
        &self,
        host: &RemoteHost,
        root: &Path,
        commit: &CommitId,
    ) -> Result<(), DeliveryTargetError> {
        Location::Remote(host).git_success(
            root,
            &["merge", "--ff-only", "--quiet", commit.as_str()],
            GIT_WORKTREE_TIMEOUT,
        )
    }

    fn add_worktree(
        &self,
        host: &RemoteHost,
        root: &Path,
        commit: &CommitId,
    ) -> Result<PathBuf, DeliveryTargetError> {
        let worktree = worktree_path(root)?;
        Location::Remote(host).git_success(
            root,
            &[
                "worktree",
                "add",
                "--detach",
                "--quiet",
                &worktree.to_string_lossy(),
                commit.as_str(),
            ],
            GIT_WORKTREE_TIMEOUT,
        )?;
        Ok(worktree)
    }

    fn remove_worktree(
        &self,
        host: &RemoteHost,
        root: &Path,
        worktree: &Path,
    ) -> Result<(), DeliveryTargetError> {
        Location::Remote(host)
            .git_success(
                root,
                &["worktree", "remove", "--force", &worktree.to_string_lossy()],
                GIT_WORKTREE_TIMEOUT,
            )
            .map_err(|error| {
                DeliveryTargetError::Failed(anyhow::anyhow!(
                    "the temporary worktree {} remains: {error}",
                    worktree.display()
                ))
            })
    }

    /// `rsync` replaces each file by renaming a complete copy over it, so a running binary is
    /// never rewritten.
    fn send_artifacts(
        &self,
        host: &RemoteHost,
        source_root: &Path,
        artifacts: &[ArtifactPath],
        directory: &Path,
    ) -> Result<(), DeliveryTargetError> {
        let mut command = Command::new("rsync");
        command
            .current_dir(source_root)
            .args(["--archive", "--relative", "--copy-links"])
            .arg(format!("--rsh=ssh {}", SSH_OPTIONS.join(" ")))
            .arg("--")
            .args(artifacts.iter().map(ArtifactPath::as_path))
            .arg(format!("{host}:{}/", directory.display()));
        let output = run_captured(command, "rsync", ARTIFACT_SEND_TIMEOUT)?;
        output
            .require_success(&format!("sending this box's build to {host}"))
            .map_err(DeliveryTargetError::Failed)
    }

    fn install(
        &self,
        host: &RemoteHost,
        directory: &Path,
        command: &InstallCommand,
        build: InstallBuild,
        source_box: &MachineName,
    ) -> Result<(), InstallError> {
        let prebuilt = match build {
            InstallBuild::Prebuilt => "1",
            InstallBuild::Compile => "",
        };
        let script = remote_install_script();
        let directory = directory.to_string_lossy();
        let kill_grace = format!(
            "--kill-after={}s",
            INSTALL_COMMAND_KILL_GRACE_REMOTE.as_secs()
        );
        let timeout_remote = format!("{}s", INSTALL_COMMAND_TIMEOUT_REMOTE.as_secs());
        let mut words = vec![
            "timeout",
            &kill_grace,
            &timeout_remote,
            "sh",
            "-c",
            &script,
            "mimux-project-deliver",
            &directory,
            source_box.as_ref(),
            prebuilt,
        ];
        words.extend(command.words().iter().map(String::as_str));
        let mut ssh = Command::new("ssh");
        ssh.args(SSH_OPTIONS)
            .args(SSH_INSTALL_OPTIONS)
            .arg("--")
            .arg(host.as_ref())
            .arg(remote_command(&words));
        let operation = format!("`{command}` on {host}");
        let status = match run_streamed(ssh, &operation, INSTALL_COMMAND_TIMEOUT)
            .map_err(DeliveryTargetError::Failed)?
        {
            StreamedExit::Exited(status) => status,
            StreamedExit::Stopped => {
                return Err(InstallError::Abandoned(anyhow::anyhow!(
                    "this box stopped waiting for {operation} after {} minutes",
                    INSTALL_COMMAND_TIMEOUT.as_secs() / 60
                )));
            }
        };
        match status.code() {
            Some(0) => Ok(()),
            Some(SSH_FAILURE_EXIT_CODE) => Err(InstallError::Abandoned(anyhow::anyhow!(
                "{operation} ended with ssh's connection failure status {SSH_FAILURE_EXIT_CODE}"
            ))),
            Some(TIMEOUT_EXPIRED_EXIT_CODE) => Err(InstallError::Ended(
                DeliveryTargetError::Failed(anyhow::anyhow!(
                    "{operation} did not finish within {} minutes and was stopped there",
                    INSTALL_COMMAND_TIMEOUT_REMOTE.as_secs() / 60
                )),
            )),
            _ => Err(InstallError::Ended(DeliveryTargetError::Failed(
                anyhow::anyhow!("{operation} failed with {status}"),
            ))),
        }
    }

    fn record_installed(
        &self,
        host: &RemoteHost,
        root: &Path,
        commit: &CommitId,
    ) -> Result<(), DeliveryTargetError> {
        Location::Remote(host).git_success(
            root,
            &[
                "config",
                "--local",
                INSTALLED_COMMIT_CONFIG_KEY,
                commit.as_str(),
            ],
            GIT_QUERY_TIMEOUT,
        )
    }
}

fn target_error_into_anyhow(error: DeliveryTargetError) -> anyhow::Error {
    match error {
        DeliveryTargetError::Failed(error) => error,
        unreachable @ DeliveryTargetError::Unreachable { .. } => anyhow::Error::new(unreachable),
    }
}

/// `<checkout>.delivery-<random hex>` beside the checkout, like branch worktrees, so it stays on
/// the checkout's filesystem and a build there resolves relative paths to the checkout's siblings.
fn worktree_path(root: &Path) -> anyhow::Result<PathBuf> {
    let mut bytes = [0_u8; WORKTREE_SUFFIX_BYTES];
    getrandom::fill(&mut bytes).context("naming a temporary worktree")?;
    let mut directory = root.as_os_str().to_owned();
    let mut suffix = format!(".{WORKTREE_NAME_PREFIX}");
    for byte in bytes {
        let _ = write!(suffix, "{byte:02x}");
    }
    directory.push(suffix);
    Ok(PathBuf::from(directory))
}

/// Reads a checkout's state; `None` when `directory` is not in a checkout with commits, or, on
/// another box, is not the root of one.
fn observe_checkout(
    location: &Location<'_>,
    directory: &Path,
) -> Result<Option<DeliveryCheckout>, DeliveryTargetError> {
    let revisions = location.git(
        directory,
        &[
            "rev-parse",
            "--show-toplevel",
            "--show-prefix",
            "HEAD",
            "--abbrev-ref",
            "HEAD",
        ],
        GIT_QUERY_TIMEOUT,
    )?;
    if revisions.status.code() == Some(128) {
        return Ok(None);
    }
    let revisions = revisions.success_stdout("git rev-parse")?;
    let lines = revisions.lines().map(str::trim).collect::<Vec<_>>();
    let (root, prefix, head, branch) = match lines[..] {
        [root, head, branch] => (root, "", head, branch),
        [root, prefix, head, branch] => (root, prefix, head, branch),
        _ => {
            return Err(DeliveryTargetError::Failed(anyhow::anyhow!(
                "unexpected git rev-parse output {revisions:?}"
            )));
        }
    };
    if matches!(location, Location::Remote(_)) && !prefix.is_empty() {
        return Ok(None);
    }
    let root = PathBuf::from(root);
    let changes = location.git(
        &root,
        &[
            "--no-optional-locks",
            "status",
            "--porcelain",
            "--untracked-files=no",
        ],
        GIT_QUERY_TIMEOUT,
    )?;
    let has_changes = !changes.success_stdout("git status")?.is_empty();
    let installed = location.git(
        &root,
        &["config", "--local", "--get", INSTALLED_COMMIT_CONFIG_KEY],
        GIT_QUERY_TIMEOUT,
    )?;
    let installed = match installed.status.code() {
        Some(1) => None,
        _ => Some(commit_id(installed.success_stdout("git config")?)?),
    };
    Ok(Some(DeliveryCheckout {
        head: commit_id(head)?,
        branch: (branch != "HEAD").then(|| CheckoutBranch::new(branch.to_owned())),
        root,
        has_changes,
        installed,
    }))
}

fn commit_id(value: &str) -> anyhow::Result<CommitId> {
    CommitId::try_new(value.to_owned()).context("reading a commit Git reported")
}

/// Runs [`platform_probe::PLATFORM_PROBE_SCRIPT`] with `arguments`.
fn observe_platform(
    location: &Location<'_>,
    arguments: &[String],
) -> Result<BoxPlatform, DeliveryTargetError> {
    let output = location.shell(
        platform_probe::PLATFORM_PROBE_SCRIPT,
        arguments,
        "platform probe",
        PLATFORM_PROBE_TIMEOUT,
    )?;
    Ok(platform_probe::parse_platform(
        output.success_stdout("platform probe")?,
    )?)
}

/// Where a command runs: here, or on another box through its SSH alias.
enum Location<'host> {
    Local,
    Remote(&'host RemoteHost),
}

impl Location<'_> {
    fn git(
        &self,
        directory: &Path,
        arguments: &[&str],
        timeout: Duration,
    ) -> Result<CapturedOutput, DeliveryTargetError> {
        let command = match self {
            Self::Local => {
                let mut command = Command::new("git");
                command
                    .arg("-C")
                    .arg(directory)
                    .args(arguments)
                    .env("GIT_TERMINAL_PROMPT", "0");
                command
            }
            Self::Remote(host) => {
                let directory = directory.to_string_lossy();
                let words = ["git", "-C", &directory]
                    .into_iter()
                    .chain(arguments.iter().copied())
                    .collect::<Vec<_>>();
                ssh_command(host, &words)
            }
        };
        let operation = format!("git {}", git_subcommand(arguments));
        self.run(command, &operation, timeout)
    }

    fn git_success(
        &self,
        directory: &Path,
        arguments: &[&str],
        timeout: Duration,
    ) -> Result<(), DeliveryTargetError> {
        let operation = format!("git {}", git_subcommand(arguments));
        Ok(self
            .git(directory, arguments, timeout)?
            .require_success(&operation)?)
    }

    /// Runs a POSIX shell script with positional `arguments`.
    fn shell(
        &self,
        script: &str,
        arguments: &[String],
        operation: &str,
        timeout: Duration,
    ) -> Result<CapturedOutput, DeliveryTargetError> {
        let words = ["sh", "-c", script, "sh"]
            .into_iter()
            .chain(arguments.iter().map(String::as_str))
            .collect::<Vec<_>>();
        let command = match self {
            Self::Local => {
                let mut command = Command::new(words[0]);
                command.args(words[1..].iter().map(OsStr::new));
                command
            }
            Self::Remote(host) => ssh_command(host, &words),
        };
        self.run(command, operation, timeout)
    }

    /// Runs `command`; on another box, a command `ssh` itself could not run fails as
    /// unreachable.
    fn run(
        &self,
        command: Command,
        operation: &str,
        timeout: Duration,
    ) -> Result<CapturedOutput, DeliveryTargetError> {
        let output = run_captured(command, operation, timeout)?;
        if let Self::Remote(host) = self
            && output.status.code() == Some(SSH_FAILURE_EXIT_CODE)
        {
            return Err(DeliveryTargetError::Unreachable {
                host: (*host).clone(),
                detail: output
                    .stderr
                    .trim()
                    .lines()
                    .last()
                    .unwrap_or("ssh failed")
                    .to_owned(),
            });
        }
        Ok(output)
    }
}

/// The Git subcommand among `arguments`, after any global options.
fn git_subcommand<'argument>(arguments: &[&'argument str]) -> &'argument str {
    arguments
        .iter()
        .copied()
        .find(|argument| !argument.starts_with('-'))
        .unwrap_or_default()
}

fn ssh_command(host: &RemoteHost, words: &[&str]) -> Command {
    let mut command = Command::new("ssh");
    command
        .args(SSH_OPTIONS)
        .arg("--")
        .arg(host.as_ref())
        .arg(remote_command(words));
    command
}
