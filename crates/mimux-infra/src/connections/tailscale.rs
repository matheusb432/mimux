use std::{path::PathBuf, process::Stdio, time::Duration};

use anyhow::Context as _;
use mimux_models::connections::{ConnectionOrigin, TailscaleAccess};
use serde::Deserialize;
use tokio::io::{AsyncRead, AsyncReadExt as _};

use crate::child_process_log::{ChildExit, ChildProcessLog, ChildProcessVerbosity};

#[derive(Clone)]
pub struct TailscaleCli {
    executable: PathBuf,
    port: u16,
}

impl TailscaleCli {
    #[must_use]
    pub const fn new(executable: PathBuf, port: u16) -> Self {
        Self { executable, port }
    }

    pub async fn status(&self) -> TailscaleAccess {
        match self.inspect().await {
            Ok(status) => status,
            Err(error) => {
                tracing::warn!(%error, "inspecting Tailscale through mimux CLI failed");
                TailscaleAccess::Unavailable("Install matching mimux and mimux-server binaries, then run `mimux tailscale status` for details.".to_owned())
            }
        }
    }

    async fn inspect(&self) -> anyhow::Result<TailscaleAccess> {
        let (_, stdout, _) = self.run(&["status", "--json"]).await?;
        let report: CliReport =
            serde_json::from_slice(&stdout).context("decoding the CLI Tailscale status")?;
        anyhow::ensure!(
            report.schema_version == 1,
            "unsupported Tailscale CLI report version"
        );
        match report.state {
            CliState::Enabled { url } => {
                let origin = ConnectionOrigin::parse(&url)?;
                anyhow::ensure!(origin.is_secure(), "Tailscale reported a non-HTTPS origin");
                Ok(TailscaleAccess::Enabled(origin))
            }
            CliState::Disabled => Ok(TailscaleAccess::Available),
            CliState::Conflict { reason } => Ok(TailscaleAccess::Conflict(reason)),
            CliState::Unavailable { reason } => Ok(TailscaleAccess::Unavailable(reason)),
        }
    }

    pub async fn set_enabled(&self, enabled: bool) -> anyhow::Result<()> {
        let (status, _, stderr) = self
            .run(&[if enabled { "enable" } else { "disable" }])
            .await?;
        anyhow::ensure!(
            status.success(),
            "{}",
            String::from_utf8_lossy(&stderr).trim()
        );
        Ok(())
    }

    async fn run(
        &self,
        arguments: &[&str],
    ) -> anyhow::Result<(std::process::ExitStatus, Vec<u8>, Vec<u8>)> {
        let mut command = tokio::process::Command::new(&self.executable);
        command
            .args(["--port", &self.port.to_string(), "tailscale"])
            .args(arguments)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let log = ChildProcessLog::for_tokio_command(&command, ChildProcessVerbosity::Debug);
        let mut child = command
            .spawn()
            .inspect_err(|error| log.spawn_failed(error))?;
        let pid = child.id();
        log.spawned(pid);
        let stdout = child
            .stdout
            .take()
            .context("capturing the Mimux CLI output")?;
        let stderr = child
            .stderr
            .take()
            .context("capturing the Mimux CLI diagnostic")?;
        let result = tokio::time::timeout(Duration::from_secs(30), async {
            tokio::try_join!(read_bounded(stdout), read_bounded(stderr), child.wait())
        })
        .await;
        match result {
            Ok(Ok((stdout, stderr, status))) => {
                log.exited(pid, &ChildExit::from(status));
                Ok((status, stdout, stderr))
            }
            failure => {
                log.signaled(pid, "SIGKILL");
                let _ = child.start_kill();
                if let Ok(Ok(status)) =
                    tokio::time::timeout(Duration::from_millis(250), child.wait()).await
                {
                    log.exited(pid, &ChildExit::from(status));
                }
                match failure {
                    Ok(Err(error)) => Err(error).context("reading Mimux CLI output"),
                    _ => anyhow::bail!("the Mimux CLI did not finish within 30 seconds"),
                }
            }
        }
    }
}

async fn read_bounded(reader: impl AsyncRead + Unpin) -> std::io::Result<Vec<u8>> {
    let mut output = Vec::new();
    reader.take(16 * 1024 + 1).read_to_end(&mut output).await?;
    if output.len() > 16 * 1024 {
        return Err(std::io::Error::other("Mimux CLI output exceeds 16 KiB"));
    }
    Ok(output)
}

#[derive(Deserialize)]
struct CliReport {
    schema_version: u8,
    #[serde(flatten)]
    state: CliState,
}

#[derive(Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
enum CliState {
    Enabled { url: String },
    Disabled,
    Conflict { reason: String },
    Unavailable { reason: String },
}
