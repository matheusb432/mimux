use std::{
    process::{ExitStatus, Stdio},
    time::Duration,
};

use mimux_application::ports::terminal_activity_client::{
    TerminalActivityClient, TerminalActivityInspectionError, TerminalPaneInspection,
};
use mimux_models::SessionName;
use tokio::io::{AsyncRead, AsyncReadExt as _};

use super::Tmux;
use crate::{
    child_process_log::{ChildExit, ChildProcessLog, ChildProcessVerbosity},
    multiplexer::driver::MultiplexerDriver as _,
};

const INSPECTION_TIMEOUT: Duration = Duration::from_secs(1);
const INSPECTION_OUTPUT_BYTES_MAX: u64 = 1024 * 1024;
const INSPECTION_PANES_MAX: usize = 8192;
// tmux titles an untitled pane with the host name, which names no program. The title comes last
// because it may contain tabs.
const INSPECTION_FORMAT: &str = "#{pane_id}\t#{session_name}\t#{&&:#{window_active},#{pane_active}}\t#{pane_current_command}\t#{?#{==:#{pane_title},#{host}},,#{pane_title}}";
/// The tmux client arguments that list every pane for inspection. The caller runs them with
/// `LC_ALL=C` and reads them with [`parse_output`].
pub(crate) const INSPECTION_ARGUMENTS: [&str; 6] =
    ["-N", "-u", "list-panes", "-a", "-F", INSPECTION_FORMAT];

/// What a finished inspection command printed and how it exited.
pub(crate) struct InspectionOutput {
    pub(crate) stdout: Vec<u8>,
    pub(crate) stderr: Vec<u8>,
    pub(crate) status: ExitStatus,
    /// Whether the caller reads this unsuccessful exit as an answer, such as finding nothing.
    pub(crate) failure_expected: bool,
}

impl TerminalActivityClient for Tmux {
    type Observer = super::output::TmuxOutputObserver;

    fn observe_output(
        &self,
        name: &SessionName,
    ) -> Result<Self::Observer, TerminalActivityInspectionError> {
        // Dropping the caller's nested `TMUX` keeps the observer on the server it inspects.
        let mut command = tokio::process::Command::from(self.command(None));
        command
            .args(super::output::observer_arguments(name))
            .env("LC_ALL", "C");
        super::output::TmuxOutputObserver::spawn(command)
    }

    async fn inspect_panes(
        &self,
    ) -> Result<Vec<TerminalPaneInspection>, TerminalActivityInspectionError> {
        // Dropping the caller's nested `TMUX` keeps this on the socket the no-server rule probes.
        let mut command = tokio::process::Command::from(self.command(None));
        command.args(INSPECTION_ARGUMENTS).env("LC_ALL", "C");
        let output = run_inspection(command, INSPECTION_TIMEOUT, |status, _| {
            self.exit_means_no_server(status)
        })
        .await?;
        if output.status.success() {
            parse_output(&output.stdout)
        } else if output.failure_expected {
            Ok(Vec::new())
        } else {
            Err(TerminalActivityInspectionError::CommandFailed)
        }
    }
}

/// Runs `command` to completion within `duration_max`, bounding its output and killing it when
/// it overruns. An unsuccessful exit that `failure_expected` accepts from its status and stderr
/// logs as routine rather than as a process failure.
pub(crate) async fn run_inspection(
    command: tokio::process::Command,
    duration_max: Duration,
    failure_expected: impl FnOnce(ExitStatus, &[u8]) -> bool,
) -> Result<InspectionOutput, TerminalActivityInspectionError> {
    run_inspection_within(
        command,
        duration_max,
        INSPECTION_OUTPUT_BYTES_MAX,
        failure_expected,
    )
    .await
}

/// Runs `command` as [`run_inspection`] does, failing once either output exceeds
/// `output_bytes_max`.
pub(crate) async fn run_inspection_within(
    command: tokio::process::Command,
    duration_max: Duration,
    output_bytes_max: u64,
    failure_expected: impl FnOnce(ExitStatus, &[u8]) -> bool,
) -> Result<InspectionOutput, TerminalActivityInspectionError> {
    run_bounded(command, duration_max, output_bytes_max, failure_expected)
        .await
        .map_err(|error| match error {
            BoundedCommandError::Spawn(source) | BoundedCommandError::Io(source) => {
                TerminalActivityInspectionError::Process(source)
            }
            BoundedCommandError::Timeout => TerminalActivityInspectionError::Timeout,
            BoundedCommandError::OutputTooLarge { .. } => {
                TerminalActivityInspectionError::InvalidOutput
            }
        })
}

/// Why a bounded command left no output to read.
#[derive(Debug, thiserror::Error)]
pub(crate) enum BoundedCommandError {
    #[error("starting the command")]
    Spawn(#[source] std::io::Error),
    #[error("the command did not finish in time")]
    Timeout,
    #[error("the command printed more than {bytes_max} bytes")]
    OutputTooLarge { bytes_max: u64 },
    #[error("waiting on the command or reading its output")]
    Io(#[source] std::io::Error),
}

/// Runs `command` to completion within `duration_max`, killing it when it overruns or either of
/// its outputs exceeds `output_bytes_max`. An unsuccessful exit that `failure_expected` accepts
/// from its status and stderr logs as routine rather than as a process failure.
pub(crate) async fn run_bounded(
    mut command: tokio::process::Command,
    duration_max: Duration,
    output_bytes_max: u64,
    failure_expected: impl FnOnce(ExitStatus, &[u8]) -> bool,
) -> Result<InspectionOutput, BoundedCommandError> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let log = ChildProcessLog::for_tokio_command(&command, ChildProcessVerbosity::Debug);
    let mut child = command
        .spawn()
        .inspect_err(|error| log.spawn_failed(error))
        .map_err(BoundedCommandError::Spawn)?;
    let pid = child.id();
    log.spawned(pid);
    let unpiped = || BoundedCommandError::Io(std::io::Error::other("output was not piped"));
    let stdout = child.stdout.take().ok_or_else(unpiped)?;
    let stderr = child.stderr.take().ok_or_else(unpiped)?;
    let result = tokio::time::timeout(duration_max, async {
        tokio::try_join!(
            read_bounded(stdout, output_bytes_max),
            read_bounded(stderr, output_bytes_max),
            async { child.wait().await.map_err(BoundedCommandError::Io) }
        )
    })
    .await
    .map_err(|_| BoundedCommandError::Timeout)
    .and_then(|result| result);
    match result {
        Ok((stdout, stderr, status)) => {
            let exit = ChildExit::from(status);
            let failure_expected = !status.success() && failure_expected(status, &stderr);
            if failure_expected {
                log.exited_with_expected_failure(pid, &exit);
            } else {
                log.exited(pid, &exit);
            }
            Ok(InspectionOutput {
                stdout,
                stderr,
                status,
                failure_expected,
            })
        }
        Err(error) => {
            log.signaled(pid, "SIGKILL");
            let _ = child.start_kill();
            if let Ok(Ok(status)) =
                tokio::time::timeout(Duration::from_millis(250), child.wait()).await
            {
                log.exited(pid, &ChildExit::from(status));
            }
            Err(error)
        }
    }
}

async fn read_bounded(
    reader: impl AsyncRead + Unpin,
    bytes_max: u64,
) -> Result<Vec<u8>, BoundedCommandError> {
    let mut output = Vec::new();
    reader
        .take(bytes_max + 1)
        .read_to_end(&mut output)
        .await
        .map_err(BoundedCommandError::Io)?;
    if output.len() as u64 > bytes_max {
        return Err(BoundedCommandError::OutputTooLarge { bytes_max });
    }
    Ok(output)
}

pub(crate) fn parse_output(
    output: &[u8],
) -> Result<Vec<TerminalPaneInspection>, TerminalActivityInspectionError> {
    let output =
        std::str::from_utf8(output).map_err(|_| TerminalActivityInspectionError::InvalidOutput)?;
    let mut panes = Vec::new();
    for (index, line) in output.lines().enumerate() {
        if index == INSPECTION_PANES_MAX {
            return Err(TerminalActivityInspectionError::InvalidOutput);
        }
        let (pane_id, line) = line
            .split_once('\t')
            .ok_or(TerminalActivityInspectionError::InvalidOutput)?;
        let pane_id = pane_id
            .strip_prefix('%')
            .and_then(|digits| super::parse_pane_number(digits.as_bytes()))
            .ok_or(TerminalActivityInspectionError::InvalidOutput)?;
        let mut fields = line.splitn(4, '\t');
        let (Some(raw_name), Some(displayed), Some(foreground_process_name), Some(title)) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        else {
            return Err(TerminalActivityInspectionError::InvalidOutput);
        };
        let displayed = match displayed {
            "1" => true,
            "0" => false,
            _ => return Err(TerminalActivityInspectionError::InvalidOutput),
        };
        if let Ok(session_name) = SessionName::try_new(raw_name.to_owned()) {
            panes.push(TerminalPaneInspection {
                session_name,
                pane_id,
                foreground_process_name: foreground_process_name.to_owned(),
                displayed,
                title: title.to_owned(),
            });
        }
    }
    Ok(panes)
}

#[cfg(test)]
mod tests {
    use mimux_models::terminal_activity::TerminalPaneId;

    use super::*;

    #[cfg(unix)]
    #[tokio::test]
    async fn only_an_absent_server_turns_a_failed_inspection_into_no_panes() {
        let sockets = tempfile::tempdir().unwrap();
        let socket: &'static std::path::Path = sockets.path().join("default").leak();
        let tmux = |script: &str| {
            let (fixture, executable) = crate::multiplexer::tests::fixture_executable(
                "tmux",
                &format!(
                    "printf '%s\\n' 'no server running on {}' >&2\n{script}",
                    socket.display()
                ),
            );
            (fixture, Tmux::at(executable).with_server_socket(socket))
        };

        let (_fixture, absent_server) = tmux("exit 1");
        assert_eq!(
            absent_server.inspect_panes().await.unwrap(),
            Vec::<TerminalPaneInspection>::new()
        );
        let (_fixture, crashed_client) = tmux("exit 2");
        assert!(matches!(
            crashed_client.inspect_panes().await,
            Err(TerminalActivityInspectionError::CommandFailed)
        ));

        // A server that answers but rejects the client, such as after a tmux upgrade, is a failure
        // whatever the client prints.
        let _server = std::os::unix::net::UnixListener::bind(socket).unwrap();
        let (_fixture, rejected_client) = tmux("exit 1");
        assert!(matches!(
            rejected_client.inspect_panes().await,
            Err(TerminalActivityInspectionError::CommandFailed)
        ));
        let (_fixture, no_panes) = tmux("exit 0");
        assert_eq!(
            no_panes.inspect_panes().await.unwrap(),
            Vec::<TerminalPaneInspection>::new()
        );
    }

    #[test]
    fn discovers_every_pane_with_its_foreground_process_and_title() {
        let pane = |id: u32, session: &str, displayed: bool, process: &str, title: &str| {
            TerminalPaneInspection {
                session_name: SessionName::try_new(session.to_owned()).unwrap(),
                pane_id: TerminalPaneId::new(id),
                foreground_process_name: process.to_owned(),
                displayed,
                title: title.to_owned(),
            }
        };
        assert_eq!(
            parse_output(
                b"%0\twork\t0\tzsh\t\n%1\twork\t1\tcargo\tbuild\tall\n%12\tother\t1\t\t\n%3\tbad.name\t1\tzsh\t\n"
            )
            .unwrap(),
            [
                pane(0, "work", false, "zsh", ""),
                pane(1, "work", true, "cargo", "build\tall"),
                pane(12, "other", true, "", "")
            ]
        );
        for invalid in [
            &b"%0\twork\t1\tzsh\n"[..],
            b"work\t1\tzsh\t\n",
            b"%x\twork\t1\tzsh\t\n",
            b"%+1\twork\t1\tzsh\t\n",
            b"%0\twork\tyes\tzsh\t\n",
            b"\xff",
        ] {
            assert!(parse_output(invalid).is_err());
        }
    }

    /// Runs `script`, accepting an exit with `accepted_code` that printed `nothing` to stderr.
    #[cfg(unix)]
    async fn inspect_accepting(script: &str, accepted_code: i32) -> InspectionOutput {
        let mut command = tokio::process::Command::new("sh");
        command.args(["-c", script]);
        let accepts = move |status: ExitStatus, stderr: &[u8]| {
            status.code() == Some(accepted_code) && stderr == b"nothing\n"
        };
        run_inspection(command, Duration::from_secs(5), accepts)
            .await
            .unwrap()
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn only_an_unsuccessful_exit_the_caller_accepts_is_an_expected_failure() {
        let expected = inspect_accepting("echo nothing >&2; exit 1", 1).await;
        assert!(expected.failure_expected);
        let unexpected = inspect_accepting("echo nothing >&2; exit 2", 1).await;
        assert!(!unexpected.failure_expected);
        let succeeded = inspect_accepting("echo nothing >&2; exit 0", 0).await;
        assert!(!succeeded.failure_expected);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn bounds_and_reaps_a_stalled_inspection() {
        let (_fixture, executable) =
            crate::multiplexer::tests::fixture_executable("tmux", "#!/bin/sh\nexec sleep 30\n");
        let client = Tmux::at(executable);
        let started = std::time::Instant::now();
        assert!(matches!(
            client.inspect_panes().await,
            Err(TerminalActivityInspectionError::Timeout)
        ));
        assert!(started.elapsed() < Duration::from_secs(3));
    }
}
