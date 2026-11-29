//! A terminal stream of a configured host's own Mimux, which `mimux terminal relay` there passes
//! through `ssh` as length-prefixed frames on its own connection.

use std::{
    io::{Read as _, Write as _},
    process::{Child, ChildStdin, ChildStdout, Stdio},
    thread::JoinHandle,
    time::{Duration, Instant},
};

use anyhow::Context as _;
use mimux_models::{RemoteHost, RemoteHostFailureKind};

use super::{
    CONNECT_TIMEOUT_SECONDS_ATTACH, MIMUX_ERROR_PREFIX, MIMUX_INVALID_INVOCATION_EXIT_CODE,
    MIMUX_UNAVAILABLE_EXIT_CODE, SHELL_COMMAND_NOT_FOUND_EXIT_CODE, SSH_FAILURE_EXIT_CODE, Ssh,
    UNSHARED_CONNECTION_OPTIONS, failure::failure_kind, remote_command, shown_stderr,
};

/// Ends a relay about 15 seconds after its host stops answering, where other connections allow
/// about 90, so a tab on a box that went to sleep stops looking connected; `ssh` probes only after
/// 5 seconds without anything from the host, and the relay's connection is its own.
const RELAY_SERVER_ALIVE_OPTIONS: [&str; 4] =
    ["-o", "ServerAliveInterval=5", "-o", "ServerAliveCountMax=3"];
/// What `ssh` says when the host left its keep-alives unanswered, as OpenSSH words it.
const SERVER_ALIVE_TIMEOUT_TEXT: &str = "not responding";
const STDERR_BYTES_KEPT_MAX: usize = 4096;
/// Bounds how long an ended relay waits for `ssh` to exit and explain why.
const EXIT_WAIT_MAX: Duration = Duration::from_secs(2);
const EXIT_POLL_INTERVAL: Duration = Duration::from_millis(10);

/// The `ssh` that runs one relay; dropping it leaves the process to [`Self::shutdown`].
pub struct SshTerminalRelay {
    host: RemoteHost,
    child: Child,
    errors: Option<JoinHandle<Vec<u8>>>,
}

/// The frames the host's Mimux sends, read with blocking reads.
pub struct SshTerminalRelayOutput {
    output: ChildStdout,
}

/// The frames sent to the host's Mimux, written with blocking writes. Dropping it ends the relay
/// there.
pub struct SshTerminalRelayInput {
    input: ChildStdin,
}

/// Why a relay's output ended: whether `ssh` reached the host at all, how it failed, and the
/// explanation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SshTerminalRelayEnd {
    kind: SshTerminalRelayEndKind,
    failure: RemoteHostFailureKind,
    reason: String,
    stopped_answering: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SshTerminalRelayEndKind {
    /// `ssh` itself failed: the host did not answer, refused, or dropped the connection.
    HostUnreachable,
    /// The host answered and its Mimux, or the shell that runs it, ended the relay.
    HostEnded,
    /// `ssh` did not exit after its output ended.
    Closed,
}

impl SshTerminalRelayEnd {
    #[must_use]
    pub const fn kind(&self) -> SshTerminalRelayEndKind {
        self.kind
    }

    /// How `ssh` or the host's Mimux failed, as their exit and error text say.
    #[must_use]
    pub const fn failure(&self) -> RemoteHostFailureKind {
        self.failure
    }

    /// Whether `ssh` gave up because the host stopped answering its keep-alives, as a box that
    /// went to sleep or lost its network does, rather than because the connection broke.
    #[must_use]
    pub const fn host_stopped_answering(&self) -> bool {
        self.stopped_answering
    }

    /// The explanation for the user.
    #[must_use]
    pub fn reason(&self) -> &str {
        &self.reason
    }

    #[must_use]
    pub fn into_reason(self) -> String {
        self.reason
    }
}

impl Ssh {
    /// Starts `mimux terminal relay` on the host without prompting for credentials.
    ///
    /// # Errors
    ///
    /// Returns an error when `ssh` cannot start.
    pub fn relay_terminal(
        &self,
        host: &RemoteHost,
    ) -> anyhow::Result<(
        SshTerminalRelay,
        SshTerminalRelayInput,
        SshTerminalRelayOutput,
    )> {
        let mut child = std::process::Command::new(self.executable)
            .arg("-T")
            .args(UNSHARED_CONNECTION_OPTIONS)
            .args(["-o", "BatchMode=yes", "-o"])
            .arg(format!("ConnectTimeout={CONNECT_TIMEOUT_SECONDS_ATTACH}"))
            .args(RELAY_SERVER_ALIVE_OPTIONS)
            .arg("--")
            .arg(host.as_ref())
            .arg(remote_command(&["mimux", "terminal", "relay"]))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| format!("running {} for {host}", self.executable))?;
        let input = child.stdin.take().context("ssh has no input pipe")?;
        let output = child.stdout.take().context("ssh has no output pipe")?;
        let errors = child
            .stderr
            .take()
            .map(|errors| std::thread::spawn(move || keep_stderr(errors)));
        Ok((
            SshTerminalRelay {
                host: host.clone(),
                child,
                errors,
            },
            SshTerminalRelayInput { input },
            SshTerminalRelayOutput { output },
        ))
    }
}

/// Reads `ssh`'s error output to its end, so it never blocks writing, keeping its start.
fn keep_stderr(mut errors: std::process::ChildStderr) -> Vec<u8> {
    let mut kept = Vec::new();
    let mut buffer = [0; 1024];
    while let Ok(read @ 1..) = errors.read(&mut buffer) {
        let room = STDERR_BYTES_KEPT_MAX.saturating_sub(kept.len());
        kept.extend_from_slice(&buffer[..read.min(room)]);
    }
    kept
}

impl SshTerminalRelayOutput {
    /// Reads one frame, or `None` at the end of the output between frames.
    ///
    /// # Errors
    ///
    /// Returns an error when reading fails, the output ends within a frame, or a frame exceeds
    /// `bytes_max`.
    pub fn read_frame(&mut self, bytes_max: usize) -> std::io::Result<Option<Vec<u8>>> {
        let mut length = [0; 4];
        match self.output.read_exact(&mut length) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
            Err(error) => return Err(error),
        }
        let length = u32::from_be_bytes(length) as usize;
        if length > bytes_max {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("a terminal frame of {length} bytes exceeds {bytes_max}"),
            ));
        }
        let mut frame = vec![0; length];
        self.output.read_exact(&mut frame)?;
        Ok(Some(frame))
    }
}

impl SshTerminalRelayInput {
    /// Writes one frame and flushes it.
    ///
    /// # Errors
    ///
    /// Returns an error when the relay no longer reads its input.
    pub fn write_frame(&mut self, frame: &[u8]) -> std::io::Result<()> {
        let length = u32::try_from(frame.len()).map_err(std::io::Error::other)?;
        self.input.write_all(&length.to_be_bytes())?;
        self.input.write_all(frame)?;
        self.input.flush()
    }
}

impl SshTerminalRelay {
    /// Explains why the relay's output ended, waiting briefly for `ssh` to exit.
    pub fn end(&mut self) -> SshTerminalRelayEnd {
        let host = &self.host;
        let deadline = Instant::now() + EXIT_WAIT_MAX;
        let status = loop {
            match self.child.try_wait() {
                Ok(Some(status)) => break Some(status),
                Ok(None) if Instant::now() < deadline => std::thread::sleep(EXIT_POLL_INTERVAL),
                Ok(None) | Err(_) => break None,
            }
        };
        let Some(status) = status else {
            return SshTerminalRelayEnd {
                kind: SshTerminalRelayEndKind::Closed,
                failure: RemoteHostFailureKind::Other,
                reason: format!("{host} closed the terminal relay"),
                stopped_answering: false,
            };
        };
        let stderr = self
            .errors
            .take()
            .and_then(|errors| errors.join().ok())
            .map_or_default(|stderr| shown_stderr(&stderr));
        let failure = match status.code() {
            Some(MIMUX_INVALID_INVOCATION_EXIT_CODE) if stderr.starts_with(MIMUX_ERROR_PREFIX) => {
                RemoteHostFailureKind::Other
            }
            code => failure_kind(code, &stderr),
        };
        let reason = match status.code() {
            Some(SSH_FAILURE_EXIT_CODE) => {
                return SshTerminalRelayEnd {
                    kind: SshTerminalRelayEndKind::HostUnreachable,
                    failure,
                    stopped_answering: stderr.contains(SERVER_ALIVE_TIMEOUT_TEXT),
                    reason: format!("cannot reach {host}: {stderr}"),
                };
            }
            Some(SHELL_COMMAND_NOT_FOUND_EXIT_CODE) => {
                format!("{host} has no mimux on its non-interactive PATH: {stderr}")
            }
            Some(MIMUX_UNAVAILABLE_EXIT_CODE) => format!(
                "the Mimux server on {host} is not running: {}",
                stderr.trim_prefix(MIMUX_ERROR_PREFIX)
            ),
            Some(MIMUX_INVALID_INVOCATION_EXIT_CODE) if !stderr.starts_with(MIMUX_ERROR_PREFIX) => {
                format!("the Mimux on {host} predates terminal relays; update it there: {stderr}")
            }
            _ => format!("the Mimux on {host} ended the terminal relay ({status}): {stderr}"),
        };
        SshTerminalRelayEnd {
            kind: SshTerminalRelayEndKind::HostEnded,
            failure,
            reason,
            stopped_answering: false,
        }
    }

    /// Ends `ssh`, which ends the relay on the host, and reaps it.
    pub fn shutdown(mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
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

    #[test]
    fn frames_pass_both_ways_on_an_unshared_connection_to_the_hosts_relay_that_ends_soon_once_silent()
     {
        let (directory, executable) = fixture_executable(
            "ssh",
            "printf '%s\\n' \"$@\" > \"$(dirname \"$0\")/arguments\"\nexec cat",
        );
        let (relay, mut input, mut output) = Ssh::at(executable).relay_terminal(&host()).unwrap();
        input.write_frame(b"hello").unwrap();
        input.write_frame(b"").unwrap();
        assert_eq!(output.read_frame(8).unwrap().unwrap(), b"hello");
        assert_eq!(output.read_frame(8).unwrap().unwrap(), b"");
        drop(input);
        assert_eq!(output.read_frame(8).unwrap(), None);
        relay.shutdown();
        let arguments = std::fs::read_to_string(directory.path().join("arguments")).unwrap();
        let arguments: Vec<_> = arguments.lines().collect();
        assert!(arguments.contains(&"ControlPath=none"), "{arguments:?}");
        assert!(arguments.contains(&"BatchMode=yes"), "{arguments:?}");
        assert!(
            arguments.contains(&"ServerAliveInterval=5")
                && arguments.contains(&"ServerAliveCountMax=3"),
            "{arguments:?}"
        );
        assert_eq!(
            arguments[arguments.len() - 2..],
            ["notebook", "'mimux' 'terminal' 'relay'"]
        );
    }

    #[test]
    fn frames_past_the_bound_or_cut_short_fail_the_output() {
        let (_directory, executable) =
            fixture_executable("ssh", "printf '\\000\\000\\000\\011'; printf 'x'");
        let (relay, _input, mut output) = Ssh::at(executable).relay_terminal(&host()).unwrap();
        assert!(output.read_frame(8).is_err());
        relay.shutdown();
        let (_directory, executable) =
            fixture_executable("ssh", "printf '\\000\\000\\000\\003'; printf 'x'");
        let (relay, _input, mut output) = Ssh::at(executable).relay_terminal(&host()).unwrap();
        assert!(output.read_frame(8).is_err());
        relay.shutdown();
    }

    #[test]
    fn ended_relays_say_whether_the_host_or_its_mimux_did_not_answer() {
        for (body, kind, failure, expected) in [
            (
                "echo 'ssh: connect to host notebook port 22: No route to host' >&2; exit 255",
                SshTerminalRelayEndKind::HostUnreachable,
                RemoteHostFailureKind::NoRoute,
                "cannot reach notebook: ssh: connect to host notebook port 22: No route to host",
            ),
            (
                "echo 'Timeout, server notebook not responding.' >&2; exit 255",
                SshTerminalRelayEndKind::HostUnreachable,
                RemoteHostFailureKind::ConnectionLost,
                "cannot reach notebook: Timeout, server notebook not responding.",
            ),
            (
                "echo 'sh: mimux: not found' >&2; exit 127",
                SshTerminalRelayEndKind::HostEnded,
                RemoteHostFailureKind::MimuxMissing,
                "notebook has no mimux on its non-interactive PATH",
            ),
            (
                "echo 'mimux: connecting failed' >&2; exit 5",
                SshTerminalRelayEndKind::HostEnded,
                RemoteHostFailureKind::MimuxServerStopped,
                "the Mimux server on notebook is not running: connecting failed",
            ),
            (
                "echo \"error: unrecognized subcommand 'relay'\" >&2; exit 2",
                SshTerminalRelayEndKind::HostEnded,
                RemoteHostFailureKind::MimuxOutdated,
                "the Mimux on notebook predates terminal relays",
            ),
        ] {
            let (_directory, executable) = fixture_executable("ssh", body);
            let (mut relay, _input, mut output) =
                Ssh::at(executable).relay_terminal(&host()).unwrap();
            assert_eq!(output.read_frame(8).unwrap(), None);
            let end = relay.end();
            assert_eq!(end.kind(), kind, "{end:?}");
            assert_eq!(end.failure(), failure, "{end:?}");
            assert!(end.reason().contains(expected), "{end:?}");
            assert_eq!(
                end.host_stopped_answering(),
                expected.contains("not responding"),
                "only keep-alives left unanswered say the host stopped answering: {end:?}"
            );
            relay.shutdown();
        }
    }
}
