//! Another box's workspace records, pulled through its own Mimux.

use std::{process::Stdio, time::Duration};

use anyhow::Context as _;
use mimux_models::{MachineName, RemoteHost};
use mimux_replica_models::ReplicaCursor;
use tokio::{
    io::{AsyncWriteExt as _, BufReader},
    process::{Child, ChildStderr, ChildStdin, ChildStdout},
};

use super::{
    CONNECT_TIMEOUT_SECONDS_ATTACH, MIMUX_ERROR_PREFIX, MIMUX_INVALID_INVOCATION_EXIT_CODE,
    SERVER_ALIVE_OPTIONS, SHELL_COMMAND_NOT_FOUND_EXIT_CODE, SSH_FAILURE_EXIT_CODE, Ssh,
    SshRemoteHosts, UNSHARED_CONNECTION_OPTIONS,
    frames::{EndedStream, ended_stream, read_frame},
    remote_command,
};

/// Names the records the host's `mimux workspace watch` asks its server for; matches the
/// variable it reads.
const WORKSPACE_WATCH_CURSOR_VARIABLE: &str = "MIMUX_WORKSPACE_WATCH_CURSOR";
/// Names this machine to the host's `mimux workspace watch` when it acknowledges the presence lists
/// it takes; matches the variable it reads.
const WORKSPACE_WATCH_ACKNOWLEDGES_AS_VARIABLE: &str = "MIMUX_WORKSPACE_WATCH_ACKNOWLEDGES_AS";
/// What the host's `mimux workspace watch` writes when its server predates the stream; matches
/// the message it writes.
const SERVER_PREDATES_MESSAGE: &str = "the server predates workspace replication";
/// Bounds one frame, matching the stream frame bound of the host's Mimux.
const WORKSPACE_FRAME_BYTES_MAX: usize = 1024 * 1024;
/// Bounds handing one acknowledgement to `ssh`, which takes it at once unless the host is silent.
const ACKNOWLEDGEMENT_SEND_TIMEOUT: Duration = Duration::from_secs(5);

/// Why a host's record stream ended.
#[derive(Debug, thiserror::Error)]
pub enum WorkspaceWatchEnd {
    /// The host's Mimux or its server predates workspace replication, or the host has no Mimux.
    #[error("{0}")]
    Unsupported(String),
    #[error(transparent)]
    Failed(anyhow::Error),
}

/// Streams another box's workspace records, one length-prefixed `WatchWorkspaceResponse` per
/// frame: an announcement, then pages of records.
pub struct SshWorkspaceObserver {
    host: RemoteHost,
    child: Child,
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
    errors: Option<ChildStderr>,
}

impl SshWorkspaceObserver {
    /// Sends the host one `WorkspacePresenceAcknowledgement` frame; once the host's stream ended,
    /// it goes nowhere and the next frame says why. A failure may leave part of the frame sent, so
    /// the watch must end.
    pub async fn acknowledge_presence(&mut self, frame: &[u8]) -> anyhow::Result<()> {
        let Some(input) = &mut self.input else {
            return Ok(());
        };
        let mut framed = u32::try_from(frame.len())?.to_be_bytes().to_vec();
        framed.extend_from_slice(frame);
        let sent = tokio::time::timeout(ACKNOWLEDGEMENT_SEND_TIMEOUT, async {
            input.write_all(&framed).await?;
            input.flush().await
        })
        .await
        .with_context(|| format!("ssh to {} took no acknowledgement in time", self.host))?;
        if let Err(error) = sent {
            tracing::debug!(host = %self.host, %error, "acknowledging presence failed");
        }
        Ok(())
    }

    /// The next frame. Fails with `ssh`'s explanation once the host's Mimux stops.
    pub async fn next_frame(&mut self) -> Result<Vec<u8>, WorkspaceWatchEnd> {
        match read_frame(&mut self.output, WORKSPACE_FRAME_BYTES_MAX, "workspace").await {
            Ok(Some(frame)) => Ok(frame),
            Ok(None) => Err(self.exit_reason().await),
            Err(error) => {
                let _ = self.child.start_kill();
                Err(WorkspaceWatchEnd::Failed(error.context(format!(
                    "reading workspace records from {}",
                    self.host
                ))))
            }
        }
    }

    async fn exit_reason(&mut self) -> WorkspaceWatchEnd {
        let host = &self.host;
        drop(self.input.take());
        let EndedStream { status, stderr } =
            ended_stream(&mut self.child, self.errors.take()).await;
        match status {
            Some(Ok(status)) => watch_end(host, status.code(), &stderr),
            Some(Err(error)) => WorkspaceWatchEnd::Failed(
                anyhow::Error::new(error).context(format!("waiting for ssh to {host}")),
            ),
            None => WorkspaceWatchEnd::Failed(anyhow::anyhow!(
                "{host} closed its workspace stream: {stderr}"
            )),
        }
    }
}

/// Classifies why the host's `mimux workspace watch` stopped from its exit status: a Mimux whose
/// argument parser rejects the command, or whose server closes the stream unanswered, predates
/// replication.
fn watch_end(host: &RemoteHost, code: Option<i32>, stderr: &str) -> WorkspaceWatchEnd {
    match code {
        Some(SSH_FAILURE_EXIT_CODE) => {
            WorkspaceWatchEnd::Failed(anyhow::anyhow!("cannot reach {host}: {stderr}"))
        }
        Some(MIMUX_INVALID_INVOCATION_EXIT_CODE) if !stderr.starts_with(MIMUX_ERROR_PREFIX) => {
            WorkspaceWatchEnd::Unsupported(format!(
                "the Mimux on {host} predates workspace replication; update it there"
            ))
        }
        Some(SHELL_COMMAND_NOT_FOUND_EXIT_CODE) => WorkspaceWatchEnd::Unsupported(format!(
            "{host} has no mimux on its non-interactive PATH: {stderr}"
        )),
        _ if stderr.contains(SERVER_PREDATES_MESSAGE) => WorkspaceWatchEnd::Unsupported(format!(
            "the Mimux server on {host} predates workspace replication; restart it on its new build"
        )),
        _ => WorkspaceWatchEnd::Failed(anyhow::anyhow!(
            "the Mimux on {host} stopped streaming workspace records: {stderr}"
        )),
    }
}

impl Ssh {
    /// Runs `mimux workspace watch` on the host on its own connection, without prompting for
    /// credentials, asking for the records after `cursor`. The remote command ends when its input
    /// closes, so dropping the observer ends it on the host.
    fn watch_workspace(
        &self,
        host: &RemoteHost,
        cursor: Option<ReplicaCursor>,
        acknowledges_as: Option<&MachineName>,
    ) -> anyhow::Result<SshWorkspaceObserver> {
        let cursor = cursor.map_or_else(
            || "start".to_owned(),
            |cursor| format!("{}:{}", cursor.incarnation.get(), cursor.sync_rev.get()),
        );
        let assignment = format!("{WORKSPACE_WATCH_CURSOR_VARIABLE}={cursor}");
        let acknowledges_as = acknowledges_as
            .map(|machine| format!("{WORKSPACE_WATCH_ACKNOWLEDGES_AS_VARIABLE}={machine}"));
        let mut remote = vec!["env", assignment.as_str()];
        remote.extend(acknowledges_as.as_deref());
        remote.extend(["mimux", "workspace", "watch"]);
        let mut command = tokio::process::Command::new(self.executable);
        command
            .arg("-T")
            .args(UNSHARED_CONNECTION_OPTIONS)
            .args(["-o", "BatchMode=yes", "-o"])
            .arg(format!("ConnectTimeout={CONNECT_TIMEOUT_SECONDS_ATTACH}"))
            .args(SERVER_ALIVE_OPTIONS)
            .arg("--")
            .arg(host.as_ref())
            .arg(remote_command(&remote))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = command
            .spawn()
            .with_context(|| format!("running {} for {host}", self.executable))?;
        let input = child.stdin.take().context("ssh has no input pipe")?;
        let output = child.stdout.take().context("ssh has no output pipe")?;
        let errors = child.stderr.take();
        Ok(SshWorkspaceObserver {
            host: host.clone(),
            child,
            input: Some(input),
            output: BufReader::new(output),
            errors,
        })
    }
}

impl SshRemoteHosts {
    /// Runs `mimux workspace <arguments>` on the host and returns its output, within
    /// `duration_max`.
    pub async fn run_workspace_command(
        &self,
        host: &RemoteHost,
        arguments: &[&str],
        duration_max: std::time::Duration,
    ) -> Result<String, WorkspaceWatchEnd> {
        let arguments: Vec<&str> = std::iter::once("workspace")
            .chain(arguments.iter().copied())
            .collect();
        let mut command = self.ssh.mimux_command(host, &arguments);
        let output = tokio::time::timeout(duration_max, command.output())
            .await
            .map_err(|_| {
                WorkspaceWatchEnd::Failed(anyhow::anyhow!(
                    "{host} did not answer within {duration_max:?}"
                ))
            })?
            .with_context(|| format!("running {} for {host}", self.ssh.executable))
            .map_err(WorkspaceWatchEnd::Failed)?;
        if output.status.success() {
            return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
        }
        let stderr = super::shown_stderr(&output.stderr);
        Err(watch_end(host, output.status.code(), &stderr))
    }

    /// Pulls `host`'s workspace records after `cursor` through its own Mimux, as the machine that
    /// acknowledges the presence lists it takes, for which `host` waits before it goes down, or as
    /// one that acknowledges none.
    pub fn watch_workspace(
        &self,
        host: &RemoteHost,
        cursor: Option<ReplicaCursor>,
        acknowledges_as: Option<&MachineName>,
    ) -> anyhow::Result<SshWorkspaceObserver> {
        self.ssh.watch_workspace(host, cursor, acknowledges_as)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host() -> RemoteHost {
        RemoteHost::try_new("gus".to_owned()).unwrap()
    }

    #[test]
    fn an_older_mimux_or_server_or_none_leaves_replication_unsupported() {
        assert!(matches!(
            watch_end(
                &host(),
                Some(2),
                "error: unrecognized subcommand 'workspace'"
            ),
            WorkspaceWatchEnd::Unsupported(_)
        ));
        assert!(matches!(
            watch_end(&host(), Some(127), "mimux: not found"),
            WorkspaceWatchEnd::Unsupported(_)
        ));
        assert!(matches!(
            watch_end(
                &host(),
                Some(5),
                "mimux: the server predates workspace replication"
            ),
            WorkspaceWatchEnd::Unsupported(_)
        ));
        assert!(matches!(
            watch_end(&host(), Some(5), "mimux: the server is not running"),
            WorkspaceWatchEnd::Failed(_)
        ));
        assert!(matches!(
            watch_end(&host(), Some(255), "connection refused"),
            WorkspaceWatchEnd::Failed(_)
        ));
    }
}
