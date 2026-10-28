use std::{process::Stdio, time::Duration};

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
    pub(crate) status: std::process::ExitStatus,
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
        let output = run_inspection(command, INSPECTION_TIMEOUT).await?;
        if output.status.success() {
            parse_output(&output.stdout)
        } else if self.exit_means_no_server(output.status) {
            Ok(Vec::new())
        } else {
            Err(TerminalActivityInspectionError::CommandFailed)
        }
    }
}

/// Runs `command` to completion within `duration_max`, bounding its output and killing it when
/// it overruns.
pub(crate) async fn run_inspection(
    mut command: tokio::process::Command,
    duration_max: Duration,
) -> Result<InspectionOutput, TerminalActivityInspectionError> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let log = ChildProcessLog::for_tokio_command(&command, ChildProcessVerbosity::Debug);
    let mut child = command
        .spawn()
        .inspect_err(|error| log.spawn_failed(error))
        .map_err(TerminalActivityInspectionError::Process)?;
    let pid = child.id();
    log.spawned(pid);
    let stdout = child
        .stdout
        .take()
        .ok_or(TerminalActivityInspectionError::InvalidOutput)?;
    let stderr = child
        .stderr
        .take()
        .ok_or(TerminalActivityInspectionError::InvalidOutput)?;
    let result = tokio::time::timeout(duration_max, async {
        tokio::try_join!(read_bounded(stdout), read_bounded(stderr), child.wait())
    })
    .await
    .map_err(|_| TerminalActivityInspectionError::Timeout)
    .and_then(|result| result.map_err(TerminalActivityInspectionError::Process));
    match result {
        Ok((stdout, stderr, status)) => {
            log.exited(pid, &ChildExit::from(status));
            Ok(InspectionOutput {
                stdout,
                stderr,
                status,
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

async fn read_bounded(reader: impl AsyncRead + Unpin) -> std::io::Result<Vec<u8>> {
    let mut output = Vec::new();
    reader
        .take(INSPECTION_OUTPUT_BYTES_MAX + 1)
        .read_to_end(&mut output)
        .await?;
    if output.len() as u64 > INSPECTION_OUTPUT_BYTES_MAX {
        return Err(std::io::Error::other(
            "tmux activity output exceeded its bound",
        ));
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
