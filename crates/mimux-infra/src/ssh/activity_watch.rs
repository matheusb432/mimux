//! Another host's terminal activity, streamed by its own Mimux through
//! `mimux terminal activity watch` on one connection.

use std::process::Stdio;

use anyhow::Context as _;
use mimux_application::ports::terminal_activity_client::{
    HostActivityClient, HostActivityWatch, HostActivityWatchError,
};
use mimux_models::RemoteHost;
use tokio::{
    io::{AsyncReadExt as _, AsyncWriteExt as _},
    process::{Child, ChildStderr, ChildStdin, ChildStdout},
};

use super::{
    CONNECT_TIMEOUT_SECONDS_ATTACH, MIMUX_ERROR_PREFIX, MIMUX_INVALID_INVOCATION_EXIT_CODE,
    MIMUX_UNAVAILABLE_EXIT_CODE, SERVER_ALIVE_OPTIONS, SHELL_COMMAND_NOT_FOUND_EXIT_CODE,
    SSH_FAILURE_EXIT_CODE, Ssh, UNSHARED_CONNECTION_OPTIONS,
    frames::{EndedStream, ended_stream},
    remote_command,
    tmux_activity::SshTmuxActivity,
};

/// Bounds one frame, matching the activity stream frame bound of the host's Mimux.
const ACTIVITY_FRAME_BYTES_MAX: usize = 1024 * 1024;

/// One `mimux terminal activity watch` on the host. Dropping it ends the command there, since its
/// input closes.
pub struct SshActivityWatch {
    host: RemoteHost,
    child: Child,
    input: ChildStdin,
    output: ChildStdout,
    /// Output read past the frames returned so far, which keeps reads cancel safe.
    buffered: Vec<u8>,
    errors: Option<ChildStderr>,
}

impl Ssh {
    /// Runs `mimux terminal activity watch` on the host on its own connection, without prompting
    /// for credentials.
    fn watch_terminal_activity(&self, host: &RemoteHost) -> anyhow::Result<SshActivityWatch> {
        let mut command = tokio::process::Command::new(self.executable);
        command
            .arg("-T")
            .args(UNSHARED_CONNECTION_OPTIONS)
            .args(["-o", "BatchMode=yes", "-o"])
            .arg(format!("ConnectTimeout={CONNECT_TIMEOUT_SECONDS_ATTACH}"))
            .args(SERVER_ALIVE_OPTIONS)
            .arg("--")
            .arg(host.as_ref())
            .arg(remote_command(&["mimux", "terminal", "activity", "watch"]))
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
        Ok(SshActivityWatch {
            host: host.clone(),
            child,
            input,
            output,
            buffered: Vec::new(),
            errors,
        })
    }
}

impl SshActivityWatch {
    /// The first whole frame in the buffered output, which it removes.
    fn take_buffered_frame(&mut self) -> anyhow::Result<Option<Vec<u8>>> {
        let Some(length) = self.buffered.first_chunk::<4>() else {
            return Ok(None);
        };
        let length = usize::try_from(u32::from_be_bytes(*length))?;
        anyhow::ensure!(
            length <= ACTIVITY_FRAME_BYTES_MAX,
            "an activity frame of {length} bytes exceeds {ACTIVITY_FRAME_BYTES_MAX}"
        );
        if self.buffered.len() < 4 + length {
            return Ok(None);
        }
        let frame = self.buffered[4..4 + length].to_vec();
        self.buffered.drain(..4 + length);
        Ok(Some(frame))
    }

    async fn read_frame(&mut self) -> anyhow::Result<Option<Vec<u8>>> {
        loop {
            if let Some(frame) = self.take_buffered_frame()? {
                return Ok(Some(frame));
            }
            if self.output.read_buf(&mut self.buffered).await? == 0 {
                anyhow::ensure!(
                    self.buffered.is_empty(),
                    "the activity stream ended within a frame"
                );
                return Ok(None);
            }
        }
    }

    async fn exit_reason(&mut self) -> HostActivityWatchError {
        let host = &self.host;
        let EndedStream { status, stderr } =
            ended_stream(&mut self.child, self.errors.take()).await;
        let status = match status {
            Some(Ok(status)) => status,
            Some(Err(error)) => {
                return HostActivityWatchError::Ended(
                    anyhow::Error::new(error).context(format!("waiting for ssh to {host}")),
                );
            }
            None => {
                return HostActivityWatchError::Ended(anyhow::anyhow!(
                    "{host} closed its activity stream: {stderr}"
                ));
            }
        };
        match status.code() {
            Some(MIMUX_INVALID_INVOCATION_EXIT_CODE) if !stderr.starts_with(MIMUX_ERROR_PREFIX) => {
                HostActivityWatchError::Unsupported(format!(
                    "the Mimux on {host} predates activity streams: {}",
                    stderr.lines().next().unwrap_or_default()
                ))
            }
            Some(SHELL_COMMAND_NOT_FOUND_EXIT_CODE) => HostActivityWatchError::Unsupported(
                format!("{host} has no mimux on its non-interactive PATH: {stderr}"),
            ),
            Some(SSH_FAILURE_EXIT_CODE) => {
                HostActivityWatchError::Ended(anyhow::anyhow!("cannot reach {host}: {stderr}"))
            }
            Some(MIMUX_UNAVAILABLE_EXIT_CODE) => HostActivityWatchError::Ended(anyhow::anyhow!(
                "the Mimux on {host} is unavailable: {}",
                stderr.strip_prefix(MIMUX_ERROR_PREFIX).unwrap_or(&stderr)
            )),
            _ => HostActivityWatchError::Ended(anyhow::anyhow!(
                "the Mimux on {host} stopped streaming activity ({status}): {stderr}"
            )),
        }
    }
}

impl HostActivityWatch for SshActivityWatch {
    async fn send(&mut self, frame: Vec<u8>) -> anyhow::Result<()> {
        let length = u32::try_from(frame.len()).context("an activity frame is too large")?;
        self.input.write_all(&length.to_be_bytes()).await?;
        self.input.write_all(&frame).await?;
        self.input
            .flush()
            .await
            .with_context(|| format!("sending activity subscriptions to {}", self.host))
    }

    /// Cancel safe: output read before a cancellation stays buffered for the next call.
    async fn next_frame(&mut self) -> Result<Vec<u8>, HostActivityWatchError> {
        match self.read_frame().await {
            Ok(Some(frame)) => Ok(frame),
            Ok(None) => Err(self.exit_reason().await),
            Err(error) => {
                let _ = self.child.start_kill();
                Err(HostActivityWatchError::Ended(
                    error.context(format!("reading activity from {}", self.host)),
                ))
            }
        }
    }
}

impl HostActivityClient for SshTmuxActivity {
    type Watch = SshActivityWatch;

    fn watch_activity(&self) -> anyhow::Result<SshActivityWatch> {
        self.ssh().watch_terminal_activity(self.host())
    }
}

#[cfg(all(test, unix))]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use super::*;
    use crate::multiplexer::tests::fixture_executable;

    fn host() -> RemoteHost {
        RemoteHost::try_new("notebook".to_owned()).unwrap()
    }

    /// Records each argument on its own line and its input in `input`, then runs `body`.
    fn watch(body: &str) -> (tempfile::TempDir, SshActivityWatch) {
        let (directory, executable) = fixture_executable(
            "ssh",
            &format!("root=$(dirname \"$0\")\nprintf '%s\\n' \"$@\" > \"$root/arguments\"\n{body}"),
        );
        let watch = Ssh::at(executable)
            .watch_terminal_activity(&host())
            .unwrap();
        (directory, watch)
    }

    #[tokio::test]
    async fn the_watch_relays_frames_both_ways_on_its_own_connection() {
        let (directory, mut watch) =
            watch("head -c 6 > \"$root/input\"\nprintf '\\000\\000\\000\\002\\010\\001'\nexit 0");
        watch.send(vec![7, 8]).await.unwrap();
        assert_eq!(watch.next_frame().await.unwrap(), [8, 1]);
        assert_eq!(
            std::fs::read(directory.path().join("input")).unwrap(),
            [0, 0, 0, 2, 7, 8]
        );
        let arguments = std::fs::read_to_string(directory.path().join("arguments")).unwrap();
        let arguments: Vec<_> = arguments.lines().collect();
        assert!(arguments.contains(&"ControlPath=none"));
        assert_eq!(
            arguments[arguments.len() - 2..],
            ["notebook", "'mimux' 'terminal' 'activity' 'watch'"]
        );
    }

    #[tokio::test]
    async fn frames_split_across_reads_or_past_their_bound_are_handled() {
        let (_directory, mut watch) = watch(
            "printf '\\000\\000'\nsleep 0.2\nprintf '\\000\\001\\011\\000\\020\\000\\001'\nexit 0",
        );
        let early = tokio::time::timeout(std::time::Duration::from_millis(50), watch.next_frame());
        assert!(early.await.is_err());
        assert_eq!(watch.next_frame().await.unwrap(), [9]);
        assert!(matches!(
            watch.next_frame().await,
            Err(HostActivityWatchError::Ended(_))
        ));
    }

    #[tokio::test]
    async fn an_older_or_missing_mimux_is_unsupported_and_other_endings_are_not() {
        for (body, unsupported) in [
            (
                "echo \"error: unrecognized subcommand 'activity'\" >&2; exit 2",
                true,
            ),
            ("echo 'sh: 1: mimux: not found' >&2; exit 127", true),
            ("echo 'mimux: invalid subscription' >&2; exit 2", false),
            ("echo 'mimux: the server is not running' >&2; exit 5", false),
            ("echo 'Connection refused' >&2; exit 255", false),
            ("exit 0", false),
        ] {
            let (_directory, mut watch) = watch(body);
            let error = watch.next_frame().await.unwrap_err();
            assert_eq!(
                matches!(error, HostActivityWatchError::Unsupported(_)),
                unsupported,
                "{body}: {error}"
            );
        }
    }
}
