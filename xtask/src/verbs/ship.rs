use std::{num::NonZeroU32, path::Path, time::Duration};

use anyhow::{Context as _, Result, bail, ensure};
use serde::Deserialize;
use tokio::time::Instant;

use super::{build, database};
use crate::task::{self, Step};

const REQUIRED_CMDS: &[&str] = &["cargo", "trunk", "tmux"];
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

fn deployment_steps(root: &Path) -> [Step; 3] {
    let mimux = root.join("target/release/mimux");
    [
        Step::new("stop Mimux", &mimux, ["down"]),
        Step::new("set up Mimux", &mimux, ["setup"]),
        Step::new("start Mimux", mimux, ["up"]),
    ]
}

fn deploy(root: &Path, release: &ReleaseExecutable) -> Result<NonZeroU32> {
    for step in deployment_steps(root) {
        eprintln!("==> {}", step.label);
        task::run(&step, root)?;
    }
    eprintln!("==> verify deployed release");
    let pid = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(wait_for_deployment(
            &root.join("target/release/mimux"),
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
    }

    eprintln!("==> build release");
    build::exec(root, true)?;
    let release = ReleaseExecutable::open(&root.join("target/release/mimux-server"))?;

    if !args.force {
        eprintln!("==> test built release before deployment");
        task::run(
            &Step::new("full test matrix", "just", ["_test-all-prebuilt"]),
            root,
        )
        .context("release built, but deployment was skipped because the test matrix failed")?;
    }

    let pid = deploy(root, &release)?;
    println!("Mimux is running (PID {pid})");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deployment_stops_then_migrates_then_starts() {
        let root = Path::new("/workspace/mimux");
        let steps = deployment_steps(root);

        assert_eq!(
            steps.map(|step| (step.label, step.program, step.args)),
            [
                (
                    "stop Mimux".to_owned(),
                    root.join("target/release/mimux"),
                    vec!["down".to_owned()],
                ),
                (
                    "set up Mimux".to_owned(),
                    root.join("target/release/mimux"),
                    vec!["setup".to_owned()],
                ),
                (
                    "start Mimux".to_owned(),
                    root.join("target/release/mimux"),
                    vec!["up".to_owned()],
                ),
            ]
        );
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
    #[test]
    fn deployment_rejects_a_running_old_executable_after_its_path_is_replaced() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("mimux-server");
        std::fs::copy("/bin/sleep", &path)?;
        let process = ServerProcess(std::process::Command::new(&path).arg("30").spawn()?);
        let pid = NonZeroU32::new(process.0.id()).context("fixture process has no PID")?;
        let original = ReleaseExecutable::open(&path)?;
        original.verify_process(pid)?;

        let replacement = directory.path().join("mimux-server-new");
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
        let path = directory.path().join("mimux-server");
        std::fs::copy("/bin/sleep", &path)?;
        let release = ReleaseExecutable::open(&path)?;
        let process = ServerProcess(std::process::Command::new(&path).arg("30").spawn()?);
        let pid = NonZeroU32::new(process.0.id()).context("fixture process has no PID")?;

        release.verify_process(pid)
    }
}
