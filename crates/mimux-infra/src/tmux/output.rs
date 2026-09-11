use std::{process::Stdio, time::Duration};

use mimux_application::ports::terminal_activity_client::{
    TerminalActivityInspectionError, TerminalOutputEvent, TerminalOutputObserver,
};
use mimux_models::SessionName;
use tokio::{
    io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader},
    process::{Child, ChildStdout, Command},
};

use crate::child_process_log::{ChildExit, ChildProcessLog, ChildProcessVerbosity};

const LINE_BYTES_MAX: u64 = 1024 * 1024;
const READY_MARKER: &[u8] = b"mimux-output-observer-ready\n";
const BELL_ESCAPE: &[u8] = b"\\007";

pub struct TmuxOutputObserver {
    child: Child,
    log: ChildProcessLog,
    output: BufReader<ChildStdout>,
    line: Vec<u8>,
    command_sent: bool,
    marker_received: bool,
    ready: bool,
    session_id: Vec<u8>,
}

impl TmuxOutputObserver {
    pub(super) fn open(
        executable: &str,
        name: &SessionName,
    ) -> Result<Self, TerminalActivityInspectionError> {
        let mut command = Command::new(executable);
        command
            .args([
                "-N",
                "-u",
                "-C",
                "attach-session",
                "-r",
                "-f",
                "ignore-size,pause-after=1",
                "-t",
                &super::exact_target(name),
            ])
            .env("LC_ALL", "C")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        let log = ChildProcessLog::for_tokio_command(&command, ChildProcessVerbosity::Info);
        let mut child = command
            .spawn()
            .inspect_err(|error| log.spawn_failed(error))
            .map_err(TerminalActivityInspectionError::Process)?;
        log.spawned(child.id());
        let output = child
            .stdout
            .take()
            .ok_or(TerminalActivityInspectionError::InvalidOutput)?;
        Ok(Self {
            child,
            log,
            output: BufReader::new(output),
            line: Vec::new(),
            command_sent: false,
            marker_received: false,
            ready: false,
            session_id: Vec::new(),
        })
    }

    fn event(&mut self) -> Result<Option<TerminalOutputEvent>, TerminalActivityInspectionError> {
        let line = &self.line;
        if line.starts_with(b"%exit")
            || line.starts_with(b"%error ")
            || line.starts_with(b"%pause ")
        {
            return Err(TerminalActivityInspectionError::CommandFailed);
        }
        if let Some(session) = line.strip_prefix(b"%session-changed ") {
            if self.ready {
                return Err(TerminalActivityInspectionError::CommandFailed);
            }
            self.session_id = session
                .split(|byte| *byte == b' ')
                .next()
                .unwrap_or_default()
                .to_vec();
        }
        if let Some(session) = line.strip_prefix(b"%session-renamed ")
            && session.split(|byte| *byte == b' ').next() == Some(self.session_id.as_slice())
        {
            return Err(TerminalActivityInspectionError::CommandFailed);
        }
        if !self.ready {
            if line == READY_MARKER {
                self.marker_received = true;
            }
            if self.marker_received && line.starts_with(b"%end ") {
                self.ready = true;
                return Ok(Some(TerminalOutputEvent::Ready));
            }
            return Ok(None);
        }
        let (output, extended) = if let Some(output) = line.strip_prefix(b"%output %") {
            (output, false)
        } else if let Some(output) = line.strip_prefix(b"%extended-output %") {
            (output, true)
        } else {
            return Ok(None);
        };
        let Some(separator) = output.iter().position(|byte| *byte == b' ') else {
            return Err(TerminalActivityInspectionError::InvalidOutput);
        };
        if separator == 0 || !output[..separator].iter().all(u8::is_ascii_digit) {
            return Err(TerminalActivityInspectionError::InvalidOutput);
        }
        let mut payload = &output[separator + 1..];
        if extended {
            let Some(separator) = payload.windows(3).position(|bytes| bytes == b" : ") else {
                return Err(TerminalActivityInspectionError::InvalidOutput);
            };
            if separator == 0 || !payload[..separator].iter().all(u8::is_ascii_digit) {
                return Err(TerminalActivityInspectionError::InvalidOutput);
            }
            payload = &payload[separator + 3..];
        }
        if payload
            .windows(BELL_ESCAPE.len())
            .any(|bytes| bytes == BELL_ESCAPE)
        {
            return Ok(Some(TerminalOutputEvent::Bell));
        }
        Ok((payload.len() > 1).then_some(TerminalOutputEvent::Output))
    }
}

impl TerminalOutputObserver for TmuxOutputObserver {
    async fn next_event(&mut self) -> Result<TerminalOutputEvent, TerminalActivityInspectionError> {
        if !self.command_sent {
            let input = self
                .child
                .stdin
                .as_mut()
                .ok_or(TerminalActivityInspectionError::InvalidOutput)?;
            // A command barrier excludes attach-time replay of incomplete escape sequences.
            input
                .write_all(b"display-message -p mimux-output-observer-ready\n")
                .await
                .map_err(TerminalActivityInspectionError::Process)?;
            self.command_sent = true;
        }
        loop {
            let remaining = LINE_BYTES_MAX + 1 - self.line.len() as u64;
            let length = (&mut self.output)
                .take(remaining)
                .read_until(b'\n', &mut self.line)
                .await
                .map_err(TerminalActivityInspectionError::Process)?;
            if length == 0 {
                return Err(TerminalActivityInspectionError::CommandFailed);
            }
            if self.line.len() as u64 > LINE_BYTES_MAX || self.line.last() != Some(&b'\n') {
                return Err(TerminalActivityInspectionError::InvalidOutput);
            }
            let event = self.event()?;
            self.line.clear();
            if let Some(event) = event {
                return Ok(event);
            }
        }
    }

    async fn shutdown(mut self) {
        let pid = self.child.id();
        self.child.stdin.take();
        let Some(exit) = reap_within_grace(&mut self.child, &self.log, pid).await else {
            return;
        };
        match exit {
            Ok(status) => self.log.exited(pid, &ChildExit::from(status)),
            Err(error) => self.log.wait_failed(pid, &error),
        }
    }
}

async fn reap_within_grace(
    child: &mut Child,
    log: &ChildProcessLog,
    pid: Option<u32>,
) -> Option<std::io::Result<std::process::ExitStatus>> {
    if let Ok(exit) = tokio::time::timeout(Duration::from_millis(250), child.wait()).await {
        return Some(exit);
    }
    log.signaled(pid, "SIGKILL");
    let _ = child.start_kill();
    tokio::time::timeout(Duration::from_millis(250), child.wait())
        .await
        .ok()
}

#[cfg(all(test, unix))]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use mimux_application::ports::terminal_activity_client::TerminalActivityClient as _;

    use super::*;
    use crate::tmux::TmuxMuxClient;

    struct PrivateTmux(tempfile::TempDir);

    impl PrivateTmux {
        fn command(&self, args: &[&str]) -> String {
            let output = std::process::Command::new("tmux")
                .args([
                    "-S",
                    self.0.path().join("socket").to_str().unwrap(),
                    "-f",
                    "/dev/null",
                ])
                .args(args)
                .env_remove("TMUX")
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            String::from_utf8(output.stdout).unwrap()
        }
    }

    impl PrivateTmux {
        fn dimensions(&self) -> String {
            self.command(&[
                "list-panes",
                "-s",
                "-t",
                "=work",
                "-F",
                "#{pane_id}:#{pane_width}:#{pane_height}",
            ])
        }
    }

    async fn event_within_two_seconds(observer: &mut TmuxOutputObserver) -> TerminalOutputEvent {
        tokio::time::timeout(Duration::from_secs(2), observer.next_event())
            .await
            .unwrap()
            .unwrap()
    }

    impl Drop for PrivateTmux {
        fn drop(&mut self) {
            let _ = std::process::Command::new("tmux")
                .args([
                    "-N",
                    "-S",
                    self.0.path().join("socket").to_str().unwrap(),
                    "kill-server",
                ])
                .output();
        }
    }

    #[tokio::test]
    async fn native_observer_ignores_tmux_redraws_but_receives_unselected_pane_output_without_resizing()
     {
        if std::process::Command::new("tmux")
            .arg("-V")
            .output()
            .is_err()
        {
            eprintln!("skipping native tmux observation: tmux is not installed");
            return;
        }
        let private = PrivateTmux(tempfile::tempdir().unwrap());
        private.command(&[
            "new-session",
            "-d",
            "-s",
            "work",
            "-x",
            "91",
            "-y",
            "27",
            "sleep 30",
        ]);
        private.command(&["set-option", "-t", "work", "status-interval", "1"]);
        private.command(&["set-option", "-t", "work", "status-right", "%H:%M:%S"]);
        private.command(&["new-window", "-d", "-t", "=work:1", "sleep 30"]);
        let before = private.dimensions();
        let (_fixture, executable) = crate::tmux::tests::fixture_tmux(&format!(
            "exec tmux -S '{}' -f /dev/null \"$@\"\n",
            private.0.path().join("socket").display()
        ));
        let client = TmuxMuxClient {
            tmux_bin: executable,
        };
        let mut observer = client
            .observe_output(&SessionName::try_new("work").unwrap())
            .unwrap();
        assert_eq!(
            event_within_two_seconds(&mut observer).await,
            TerminalOutputEvent::Ready
        );
        private.command(&["rename-window", "-t", "=work:0", "metadata-only"]);
        assert!(
            tokio::time::timeout(Duration::from_millis(1200), observer.next_event())
                .await
                .is_err()
        );
        assert_eq!(private.dimensions(), before);
        private.command(&[
            "respawn-pane",
            "-k",
            "-t",
            "=work:1.0",
            "printf 'new information'; sleep 30",
        ]);
        assert_eq!(
            event_within_two_seconds(&mut observer).await,
            TerminalOutputEvent::Output
        );
        private.command(&[
            "respawn-pane",
            "-k",
            "-t",
            "=work:1.0",
            "printf 'done\\a'; sleep 30",
        ]);
        assert_eq!(
            event_within_two_seconds(&mut observer).await,
            TerminalOutputEvent::Bell
        );
        observer.shutdown().await;
        assert!(private.command(&["list-clients", "-t", "=work"]).is_empty());
        let mut observer = client
            .observe_output(&SessionName::try_new("work").unwrap())
            .unwrap();
        assert_eq!(
            event_within_two_seconds(&mut observer).await,
            TerminalOutputEvent::Ready
        );
        assert!(
            tokio::time::timeout(Duration::from_millis(100), observer.next_event())
                .await
                .is_err()
        );
        private.command(&["rename-session", "-t", "=work", "renamed"]);
        assert!(
            tokio::time::timeout(Duration::from_secs(2), observer.next_event())
                .await
                .unwrap()
                .is_err()
        );
        observer.shutdown().await;
    }

    #[tokio::test]
    async fn observer_skips_startup_replay_and_handles_both_control_output_formats() {
        let (_fixture, executable) = crate::tmux::tests::fixture_tmux(
            r"
read -r command
printf '%%output %%1 replay\n%%begin 1 1 0\nmimux-output-observer-ready\n%%end 1 1 0\n'
printf '%%window-renamed @1 title\n%%output %%1 data\\033\n%%extended-output %%2 0 : other\\377\n%%output %%1 ring\\007\n%%pause %%1\n'
exec cat
",
        );
        let mut observer =
            TmuxOutputObserver::open(&executable, &SessionName::try_new("work").unwrap()).unwrap();
        for expected in [
            TerminalOutputEvent::Ready,
            TerminalOutputEvent::Output,
            TerminalOutputEvent::Output,
            TerminalOutputEvent::Bell,
        ] {
            assert_eq!(event_within_two_seconds(&mut observer).await, expected);
        }
        assert!(observer.next_event().await.is_err());
        observer.shutdown().await;
    }
}
