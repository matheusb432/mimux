use std::{path::PathBuf, process::Stdio, time::Duration};

use anyhow::Context as _;
use mimux_models::connections::{
    HttpsConnectionOrigin, TAILSCALE_CLI_DURATION_MAX, TailscaleAccess, TailscaleNodeAddresses,
    TailscaleServeReport, TailscaleUnavailable, TailscaleUnavailableReason,
};
use serde::Deserialize;
use tokio::io::{AsyncRead, AsyncReadExt as _};

use crate::child_process_log::{ChildExit, ChildProcessLog, ChildProcessVerbosity};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// Time the server grants one `mimux tailscale` process: its Tailscale budget plus startup and
/// report output.
const MIMUX_CLI_DURATION_MAX: Duration =
    TAILSCALE_CLI_DURATION_MAX.saturating_add(Duration::from_secs(2));

#[derive(Clone)]
pub struct TailscaleCli {
    executable: PathBuf,
    port: u16,
}

/// Failure to obtain a trustworthy report from the `mimux tailscale` subprocess.
#[derive(Debug, thiserror::Error)]
pub enum TailscaleCliError {
    #[error(
        "mimux-server cannot use the mimux beside it, which is missing or of another build. Install matching builds of both; `mimux doctor` names what differs."
    )]
    Incompatible(#[source] anyhow::Error),
    #[error(
        "the Mimux CLI did not finish within {} seconds",
        MIMUX_CLI_DURATION_MAX.as_secs()
    )]
    TimedOut,
    #[error("running the Mimux CLI failed; run `mimux tailscale status` for details")]
    Process(#[source] anyhow::Error),
    /// The CLI exited without a report. `diagnostic` holds its stderr for logs only.
    #[error("the Mimux CLI failed; run `mimux tailscale status` for details")]
    Rejected {
        exit_code: Option<i32>,
        diagnostic: String,
    },
}

impl TailscaleCliError {
    /// Classifies this failure as the Tailscale unavailability category clients present.
    #[must_use]
    pub const fn reason(&self) -> TailscaleUnavailableReason {
        match self {
            Self::Incompatible(_) => TailscaleUnavailableReason::CliIncompatible,
            Self::TimedOut => TailscaleUnavailableReason::CommandTimedOut,
            Self::Process(_) | Self::Rejected { .. } => TailscaleUnavailableReason::CommandFailed,
        }
    }
}

/// Failure to enable or disable the Mimux Serve mapping.
#[derive(Debug, thiserror::Error)]
pub enum SetTailscaleAccessError {
    #[error(transparent)]
    Cli(#[from] TailscaleCliError),
    /// Serve configuration Mimux does not own blocks the change. `diagnostic` is for logs only.
    #[error("the Tailscale Serve configuration conflicts with Mimux")]
    Conflict { diagnostic: String },
    #[error("Tailscale is unavailable ({})", .0.reason.code())]
    Unavailable(TailscaleUnavailable),
}

/// `mimux tailscale` subcommand whose versioned report the server decodes.
#[derive(Clone, Copy)]
enum TailscaleCliCommand {
    Status,
    Enable,
    Disable,
}

impl TailscaleCliCommand {
    const fn argument(self) -> &'static str {
        match self {
            Self::Status => "status",
            Self::Enable => "enable",
            Self::Disable => "disable",
        }
    }

    /// Returns the exit code documented for `state`, or `None` when this command cannot report it.
    const fn exit_code(self, state: &CliState) -> Option<i32> {
        match (self, state) {
            (Self::Status | Self::Enable, CliState::Enabled { .. })
            | (Self::Disable, CliState::Disabled) => Some(0),
            (Self::Status, CliState::Disabled) => Some(3),
            (_, CliState::Conflict { .. }) => Some(4),
            (_, CliState::Unavailable { .. }) => Some(5),
            (Self::Enable, CliState::Disabled) | (Self::Disable, CliState::Enabled { .. }) => None,
        }
    }

    /// Exit codes that carry a versioned report for this command.
    const fn reported_exit_codes(self) -> &'static [i32] {
        match self {
            Self::Status => &[0, 3, 4, 5],
            Self::Enable | Self::Disable => &[0, 4, 5],
        }
    }
}

impl TailscaleCli {
    #[must_use]
    pub const fn new(executable: PathBuf, port: u16) -> Self {
        Self { executable, port }
    }

    pub async fn status(&self) -> TailscaleServeReport {
        match self.inspect().await {
            Ok(report) => report,
            Err(error) => {
                tracing::warn!(error = ?error, "inspecting Tailscale through mimux CLI failed");
                TailscaleAccess::Unavailable(TailscaleUnavailable {
                    reason: error.reason(),
                    message: error.to_string(),
                })
                .into()
            }
        }
    }

    async fn inspect(&self) -> Result<TailscaleServeReport, TailscaleCliError> {
        self.report(TailscaleCliCommand::Status).await
    }

    /// Applies the requested mapping and returns what the CLI reported of the resulting mapping.
    ///
    /// # Errors
    ///
    /// Returns the typed conflict or unavailable reason from the CLI report, or a CLI failure
    /// when no trustworthy report exists.
    pub async fn set_enabled(
        &self,
        enabled: bool,
    ) -> Result<TailscaleServeReport, SetTailscaleAccessError> {
        let command = if enabled {
            TailscaleCliCommand::Enable
        } else {
            TailscaleCliCommand::Disable
        };
        let report = self.report(command).await?;
        match report.access {
            TailscaleAccess::Conflict(diagnostic) => {
                Err(SetTailscaleAccessError::Conflict { diagnostic })
            }
            TailscaleAccess::Unavailable(error) => Err(SetTailscaleAccessError::Unavailable(error)),
            TailscaleAccess::Enabled(_) | TailscaleAccess::Available => Ok(report),
        }
    }

    /// Runs `command` with a JSON report and decodes the report its exit code promises.
    async fn report(
        &self,
        command: TailscaleCliCommand,
    ) -> Result<TailscaleServeReport, TailscaleCliError> {
        let (status, stdout, stderr) = self.run(&[command.argument(), "--json"]).await?;
        if !status
            .code()
            .is_some_and(|code| command.reported_exit_codes().contains(&code))
        {
            return Err(TailscaleCliError::Rejected {
                exit_code: status.code(),
                diagnostic: String::from_utf8_lossy(&stderr).trim().to_owned(),
            });
        }
        decode_report(command, status, &stdout).map_err(TailscaleCliError::Incompatible)
    }

    async fn run(
        &self,
        arguments: &[&str],
    ) -> Result<(std::process::ExitStatus, Vec<u8>, Vec<u8>), TailscaleCliError> {
        let mut command = tokio::process::Command::new(&self.executable);
        command
            .args(["--port", &self.port.to_string(), "tailscale"])
            .args(arguments)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        // A detached server would otherwise open a console for this child.
        #[cfg(windows)]
        command.creation_flags(CREATE_NO_WINDOW);
        let log = ChildProcessLog::for_tokio_command(&command, ChildProcessVerbosity::Debug);
        let mut child = command
            .spawn()
            .inspect_err(|error| log.spawn_failed(error))
            .map_err(|error| match error.kind() {
                std::io::ErrorKind::NotFound => TailscaleCliError::Incompatible(error.into()),
                _ => TailscaleCliError::Process(error.into()),
            })?;
        let pid = child.id();
        log.spawned(pid);
        let stdout = child
            .stdout
            .take()
            .context("capturing Mimux CLI stdout")
            .map_err(TailscaleCliError::Process)?;
        let stderr = child
            .stderr
            .take()
            .context("capturing Mimux CLI stderr")
            .map_err(TailscaleCliError::Process)?;
        let result = tokio::time::timeout(MIMUX_CLI_DURATION_MAX, async {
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
                    Ok(Err(error)) => Err(TailscaleCliError::Process(error.into())),
                    _ => Err(TailscaleCliError::TimedOut),
                }
            }
        }
    }
}

fn decode_report(
    command: TailscaleCliCommand,
    status: std::process::ExitStatus,
    stdout: &[u8],
) -> anyhow::Result<TailscaleServeReport> {
    let report: CliReport =
        serde_json::from_slice(stdout).context("decoding the CLI Tailscale report")?;
    anyhow::ensure!(
        report.schema_version == 1,
        "unsupported Tailscale CLI report version"
    );
    let expected_exit = command
        .exit_code(&report.state)
        .context("Tailscale CLI reported a state its command cannot produce")?;
    anyhow::ensure!(
        status.code() == Some(expected_exit),
        "Tailscale CLI report disagrees with its exit status"
    );
    match report.state {
        CliState::Enabled { url, addresses } => {
            let origin = HttpsConnectionOrigin::try_new(&url)
                .context("Tailscale reported an invalid HTTPS origin")?;
            Ok(TailscaleServeReport {
                access: TailscaleAccess::Enabled(origin),
                node_addresses: TailscaleNodeAddresses::from_reported(addresses),
            })
        }
        CliState::Disabled => Ok(TailscaleAccess::Available.into()),
        CliState::Conflict { reason } => Ok(TailscaleAccess::Conflict(reason).into()),
        CliState::Unavailable { code, reason } => {
            let reason_code = TailscaleUnavailableReason::from_code(&code)
                .context("unsupported Tailscale unavailability code")?;
            Ok(TailscaleAccess::Unavailable(TailscaleUnavailable {
                reason: reason_code,
                message: reason,
            })
            .into())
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
    Enabled {
        url: String,
        /// Absent from a report of a CLI that predates listing them.
        #[serde(default)]
        addresses: Vec<std::net::IpAddr>,
    },
    Disabled,
    Conflict {
        reason: String,
    },
    Unavailable {
        code: String,
        reason: String,
    },
}
