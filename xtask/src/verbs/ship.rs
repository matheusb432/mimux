use std::{
    num::NonZeroU32,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context as _, Result, bail, ensure};
use serde::Deserialize;
use tokio::time::Instant;

use super::{build, database};
use crate::task::{self, Step};

const REQUIRED_CMDS: &[&str] = &["cargo", "trunk", "tmux"];
const BUILT_DIRECTORY: &str = "target/release";
// Release builds replace `target/release`; the service runs these copies so a restart cannot pick
// up a later build.
const DEPLOYED_DIRECTORY: &str = ".run/ship";
const CLI_EXECUTABLE: &str = "mimux";
const SERVER_EXECUTABLE: &str = "mimux-server";
const DEPLOYMENT_READY_TIMEOUT: Duration = Duration::from_secs(10);
const DEPLOYMENT_POLL_INTERVAL: Duration = Duration::from_millis(200);

#[derive(Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
enum DeploymentStatus {
    Healthy { pid: NonZeroU32 },
}

struct ReleaseExecutable {
    file: std::fs::File,
}

impl ReleaseExecutable {
    fn open(path: &Path) -> Result<Self> {
        let file = std::fs::File::open(path)
            .with_context(|| format!("opening the built server {}", path.display()))?;
        Ok(Self { file })
    }

    fn verify_process(&self, pid: NonZeroU32) -> Result<()> {
        let expected = self.file.metadata()?;
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::fs::MetadataExt as _;

            let running = std::fs::metadata(format!("/proc/{pid}/exe"))
                .with_context(|| format!("reading the executable of Mimux process {pid}"))?;
            ensure!(
                running.dev() == expected.dev() && running.ino() == expected.ino(),
                "Mimux process {pid} is not running the release executable built by this ship; deployment verification failed"
            );
        }
        #[cfg(not(target_os = "linux"))]
        let _ = (pid, expected);
        Ok(())
    }
}

async fn wait_for_deployment(mimux: &Path, timeout: Duration) -> Result<NonZeroU32> {
    let deadline = Instant::now() + timeout;
    loop {
        let output = tokio::time::timeout_at(
            deadline,
            tokio::process::Command::new(mimux)
                .args(["status", "--json"])
                .kill_on_drop(true)
                .output(),
        )
        .await
        .context("timed out waiting for the deployed Mimux server")?
        .context("inspecting the deployed Mimux server")?;
        if output.status.success() {
            let DeploymentStatus::Healthy { pid } = serde_json::from_slice(&output.stdout)
                .context("Mimux status did not report a healthy server process")?;
            return Ok(pid);
        }
        ensure!(
            Instant::now() < deadline,
            "deployed Mimux server did not become healthy: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        tokio::time::sleep_until((Instant::now() + DEPLOYMENT_POLL_INTERVAL).min(deadline)).await;
    }
}

fn preflight(have_command: &dyn Fn(&str) -> bool) -> Result<()> {
    let missing_commands = REQUIRED_CMDS
        .iter()
        .copied()
        .filter(|command| !have_command(command))
        .collect::<Vec<_>>();
    if !missing_commands.is_empty() {
        bail!(
            "required commands are missing: {}\nrun `just bootstrap`, then retry `just ship`",
            missing_commands.join(", ")
        );
    }

    Ok(())
}

fn executable(directory: &Path, name: &str) -> PathBuf {
    directory.join(format!("{name}{}", std::env::consts::EXE_SUFFIX))
}

struct Deployment {
    stop: Step,
    start: [Step; 2],
}

fn deployment(root: &Path) -> Deployment {
    let deployed_cli = executable(&root.join(DEPLOYED_DIRECTORY), CLI_EXECUTABLE);
    Deployment {
        stop: Step::new(
            "stop Mimux",
            executable(&root.join(BUILT_DIRECTORY), CLI_EXECUTABLE),
            ["down"],
        ),
        start: [
            Step::new(
                "set up Mimux",
                &deployed_cli,
                ["setup", "--non-interactive"],
            ),
            Step::new("start Mimux", deployed_cli, ["up"]),
        ],
    }
}

/// Copies the built executables into the deployed directory, replacing each by rename so a
/// running server keeps its file.
fn install_release(root: &Path) -> Result<()> {
    let built = root.join(BUILT_DIRECTORY);
    let deployed = root.join(DEPLOYED_DIRECTORY);
    std::fs::create_dir_all(&deployed)
        .with_context(|| format!("creating {}", deployed.display()))?;
    for name in [CLI_EXECUTABLE, SERVER_EXECUTABLE] {
        let target = executable(&deployed, name);
        let staged = deployed.join(format!("{name}.staged"));
        std::fs::copy(executable(&built, name), &staged)
            .with_context(|| format!("staging {}", staged.display()))?;
        std::fs::rename(&staged, &target)
            .with_context(|| format!("installing {}", target.display()))?;
    }
    Ok(())
}

fn deploy(root: &Path) -> Result<NonZeroU32> {
    let Deployment { stop, start } = deployment(root);
    eprintln!("==> {}", stop.label);
    task::run(&stop, root)?;
    eprintln!("==> install release");
    install_release(root)?;
    let deployed = root.join(DEPLOYED_DIRECTORY);
    let release = ReleaseExecutable::open(&executable(&deployed, SERVER_EXECUTABLE))?;
    for step in start {
        eprintln!("==> {}", step.label);
        task::run(&step, root)?;
    }
    eprintln!("==> verify deployed release");
    let pid = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(wait_for_deployment(
            &executable(&deployed, CLI_EXECUTABLE),
            DEPLOYMENT_READY_TIMEOUT,
        ))?;
    release.verify_process(pid)?;
    Ok(pid)
}

pub fn exec(root: &Path, args: &crate::cli::ShipArgs) -> Result<()> {
    preflight(&|command| which::which(command).is_ok())?;
    database::setup_development(root)?;

    if !args.force {
        eprintln!("==> quality checks before deployment");
        task::run(&Step::new("quality check", "just", ["check"]), root)?;
        eprintln!("==> tests before deployment");
        task::run(
            &Step::new("host tests and doctests", "just", ["test-all"]),
            root,
        )
        .context("deployment was skipped because tests failed")?;
    }

    eprintln!("==> build release");
    build::exec(root, true)?;

    let pid = deploy(root)?;
    println!("Mimux is running (PID {pid})");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Names copies of `sleep` after it, since a multi-call coreutils, such as the uutils one
    /// Ubuntu ships, picks its program by its executable's name.
    #[cfg(target_os = "linux")]
    const SLEEP_COPY_NAME: &str = "sleep";

    #[test]
    fn deployment_stops_with_the_build_then_sets_up_and_starts_the_deployed_copy() {
        let root = Path::new("/workspace/mimux");
        let Deployment { stop, start } = deployment(root);
        let built_cli = executable(&root.join("target/release"), "mimux");
        let deployed_cli = executable(&root.join(".run/ship"), "mimux");

        assert_eq!(
            (stop.program, stop.args),
            (built_cli, vec!["down".to_owned()])
        );
        assert_eq!(
            start.map(|step| (step.program, step.args)),
            [
                (
                    deployed_cli.clone(),
                    vec!["setup".to_owned(), "--non-interactive".to_owned()],
                ),
                (deployed_cli, vec!["up".to_owned()]),
            ]
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn installing_a_release_replaces_deployed_files_instead_of_rewriting_them() -> Result<()> {
        use std::os::unix::fs::MetadataExt as _;

        let root = tempfile::tempdir()?;
        let built = root.path().join(BUILT_DIRECTORY);
        let deployed = root.path().join(DEPLOYED_DIRECTORY);
        std::fs::create_dir_all(&built)?;
        std::fs::create_dir_all(&deployed)?;
        for name in [CLI_EXECUTABLE, SERVER_EXECUTABLE] {
            std::fs::write(executable(&built, name), format!("new {name}"))?;
        }
        let running_server = executable(&deployed, SERVER_EXECUTABLE);
        std::fs::write(&running_server, "old server")?;
        let running = std::fs::File::open(&running_server)?;

        install_release(root.path())?;

        assert_eq!(
            std::fs::read_to_string(&running_server)?,
            "new mimux-server"
        );
        assert_eq!(
            std::fs::read_to_string(executable(&deployed, CLI_EXECUTABLE))?,
            "new mimux"
        );
        assert_ne!(
            running.metadata()?.ino(),
            std::fs::metadata(&running_server)?.ino()
        );
        Ok(())
    }

    #[test]
    fn preflight_fails_on_missing_required_command() {
        let result = preflight(&|command| command != "trunk");
        assert!(result.is_err(), "must fail when trunk is missing");
        let error = result.unwrap_err().to_string();
        assert!(error.contains("trunk"), "got: {error}");
        assert!(error.contains("just bootstrap"), "got: {error}");
        assert!(error.contains("just ship"), "got: {error}");
    }

    #[test]
    fn preflight_does_not_require_tailscale_or_curl() {
        assert!(preflight(&|command| matches!(command, "cargo" | "trunk" | "tmux")).is_ok());
    }

    #[cfg(target_os = "linux")]
    struct ServerProcess(std::process::Child);

    #[cfg(target_os = "linux")]
    impl Drop for ServerProcess {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    #[cfg(target_os = "linux")]
    const FIXTURE_PROCESS_READY_TIMEOUT: Duration = Duration::from_secs(5);
    #[cfg(target_os = "linux")]
    const FIXTURE_PROCESS_POLL_INTERVAL: Duration = Duration::from_millis(5);

    #[cfg(target_os = "linux")]
    impl ServerProcess {
        /// Starts the `sleep` copy at `path` and returns once `/proc` reports the process running
        /// it. `/proc/<pid>/exe` can still name the test binary right after `spawn` returns, and a
        /// just-written copy can stay open for writing a moment after it is closed, which fails
        /// exec with `ETXTBSY`.
        fn start_sleep_copy(path: &Path) -> Result<Self> {
            let deadline = std::time::Instant::now() + FIXTURE_PROCESS_READY_TIMEOUT;
            let process = Self(spawn_sleep_copy(path, deadline)?);
            wait_until_running(&process.0, path, deadline)?;
            Ok(process)
        }
    }

    #[cfg(target_os = "linux")]
    fn spawn_sleep_copy(path: &Path, deadline: std::time::Instant) -> Result<std::process::Child> {
        loop {
            match std::process::Command::new(path).arg("30").spawn() {
                Ok(child) => return Ok(child),
                Err(error)
                    if error.kind() == std::io::ErrorKind::ExecutableFileBusy
                        && std::time::Instant::now() < deadline =>
                {
                    std::thread::sleep(FIXTURE_PROCESS_POLL_INTERVAL);
                }
                Err(error) => {
                    return Err(error).with_context(|| format!("starting {}", path.display()));
                }
            }
        }
    }

    #[cfg(target_os = "linux")]
    fn wait_until_running(
        process: &std::process::Child,
        path: &Path,
        deadline: std::time::Instant,
    ) -> Result<()> {
        use std::os::unix::fs::MetadataExt as _;

        let expected = std::fs::metadata(path)?;
        let running_executable = format!("/proc/{}/exe", process.id());
        loop {
            let running = std::fs::metadata(&running_executable).ok();
            if running.is_some_and(|running| {
                running.dev() == expected.dev() && running.ino() == expected.ino()
            }) {
                return Ok(());
            }
            ensure!(
                std::time::Instant::now() < deadline,
                "fixture process {} did not start running {}",
                process.id(),
                path.display()
            );
            std::thread::sleep(FIXTURE_PROCESS_POLL_INTERVAL);
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn deployment_rejects_a_running_old_executable_after_its_path_is_replaced() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join(SLEEP_COPY_NAME);
        std::fs::copy("/bin/sleep", &path)?;
        let process = ServerProcess::start_sleep_copy(&path)?;
        let pid = NonZeroU32::new(process.0.id()).context("fixture process has no PID")?;
        let original = ReleaseExecutable::open(&path)?;
        original.verify_process(pid)?;

        let replacement = directory.path().join("replacement");
        std::fs::create_dir(&replacement)?;
        let replacement = replacement.join(SLEEP_COPY_NAME);
        std::fs::copy("/bin/sleep", &replacement)?;
        std::fs::rename(replacement, &path)?;
        let release = ReleaseExecutable::open(&path)?;

        let error = release.verify_process(pid).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("not running the release executable")
        );
        original.verify_process(pid)?;
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn deployment_accepts_the_process_started_from_the_built_executable() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join(SLEEP_COPY_NAME);
        std::fs::copy("/bin/sleep", &path)?;
        let release = ReleaseExecutable::open(&path)?;
        let process = ServerProcess::start_sleep_copy(&path)?;
        let pid = NonZeroU32::new(process.0.id()).context("fixture process has no PID")?;

        release.verify_process(pid)
    }
}
