use std::{process::Stdio, time::Duration};

use mimux_application::ports::terminal_activity_client::{
    TerminalActivityClient, TerminalActivityInspectionError, TerminalPaneInspection,
};
use mimux_models::SessionName;
use tokio::io::{AsyncRead, AsyncReadExt as _};

use super::TmuxMuxClient;
use crate::child_process_log::{ChildExit, ChildProcessLog, ChildProcessVerbosity};

const INSPECTION_TIMEOUT: Duration = Duration::from_secs(1);
const INSPECTION_OUTPUT_BYTES_MAX: u64 = 1024 * 1024;
const INSPECTION_PANES_MAX: usize = 8192;
const INSPECTION_FORMAT: &str = "#{session_name}\t#{pane_current_command}";

impl TerminalActivityClient for TmuxMuxClient {
    type Observer = super::output::TmuxOutputObserver;

    fn observe_output(
        &self,
        name: &SessionName,
    ) -> Result<Self::Observer, TerminalActivityInspectionError> {
        super::output::TmuxOutputObserver::open(&self.tmux_bin, name)
    }

    async fn inspect_panes(
        &self,
    ) -> Result<Vec<TerminalPaneInspection>, TerminalActivityInspectionError> {
        let mut command = tokio::process::Command::new(&self.tmux_bin);
        command
            .args(["-N", "-u", "list-panes", "-a", "-F", INSPECTION_FORMAT])
            .env("LC_ALL", "C")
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
        let result = tokio::time::timeout(INSPECTION_TIMEOUT, async {
            tokio::try_join!(read_bounded(stdout), read_bounded(stderr), child.wait())
        })
        .await
        .map_err(|_| TerminalActivityInspectionError::Timeout)
        .and_then(|result| result.map_err(TerminalActivityInspectionError::Process));
        let (stdout, stderr, status) = match result {
            Ok(output) => output,
            Err(error) => {
                log.signaled(pid, "SIGKILL");
                let _ = child.start_kill();
                if let Ok(Ok(status)) =
                    tokio::time::timeout(Duration::from_millis(250), child.wait()).await
                {
                    log.exited(pid, &ChildExit::from(status));
                }
                return Err(error);
            }
        };
        log.exited(pid, &ChildExit::from(status));
        if !status.success() {
            let error = String::from_utf8_lossy(&stderr);
            if status.code() == Some(1)
                && (error.starts_with("no server running on ")
                    || error.contains(" (No such file or directory)"))
            {
                return Ok(Vec::new());
            }
            return Err(TerminalActivityInspectionError::CommandFailed);
        }
        parse_output(&stdout)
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

fn parse_output(
    output: &[u8],
) -> Result<Vec<TerminalPaneInspection>, TerminalActivityInspectionError> {
    let output =
        std::str::from_utf8(output).map_err(|_| TerminalActivityInspectionError::InvalidOutput)?;
    let mut panes = Vec::new();
    for (index, line) in output.lines().enumerate() {
        if index == INSPECTION_PANES_MAX {
            return Err(TerminalActivityInspectionError::InvalidOutput);
        }
        let (raw_name, foreground_process_name) = line
            .split_once('\t')
            .ok_or(TerminalActivityInspectionError::InvalidOutput)?;
        let session_name = SessionName::try_new(raw_name)
            .map_err(|_| TerminalActivityInspectionError::InvalidOutput)?;
        if session_name.as_ref() == raw_name {
            panes.push(TerminalPaneInspection {
                session_name,
                foreground_process_name: foreground_process_name.to_owned(),
            });
        }
    }
    Ok(panes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovers_every_pane_with_its_foreground_process() {
        let pane = |session: &str, process: &str| TerminalPaneInspection {
            session_name: SessionName::try_new(session).unwrap(),
            foreground_process_name: process.to_owned(),
        };
        assert_eq!(
            parse_output(b"work\tzsh\nwork\tcargo\nother\t\nbad.name\tzsh\n").unwrap(),
            [
                pane("work", "zsh"),
                pane("work", "cargo"),
                pane("other", "")
            ]
        );
        assert!(parse_output(b"work\n").is_err());
        assert!(parse_output(b"\xff").is_err());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn bounds_and_reaps_a_stalled_inspection() {
        let (_fixture, executable) =
            super::super::tests::fixture_tmux("#!/bin/sh\nexec sleep 30\n");
        let client = TmuxMuxClient {
            tmux_bin: executable,
        };
        let started = std::time::Instant::now();
        assert!(matches!(
            client.inspect_panes().await,
            Err(TerminalActivityInspectionError::Timeout)
        ));
        assert!(started.elapsed() < Duration::from_secs(3));
    }
}
