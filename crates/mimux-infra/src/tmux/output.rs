use std::{collections::HashMap, process::Stdio, time::Duration};

use mimux_application::ports::terminal_activity_client::{
    TerminalActivityInspectionError, TerminalOutputEvent, TerminalOutputObserver,
};
use mimux_models::{SessionName, terminal_activity::TerminalPaneId};
use terminal_signals::{TerminalSignalScanner, TerminalSignals};
use tokio::{
    io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader},
    process::{Child, ChildStdout, Command},
};

use crate::child_process_log::{ChildExit, ChildProcessLog, ChildProcessVerbosity};

mod terminal_signals;

const LINE_BYTES_MAX: u64 = 1024 * 1024;
const READY_MARKER: &[u8] = b"mimux-output-observer-ready\n";
/// Bounds the per-pane scanner state; a session with more panes evicts an arbitrary scanner.
const SCANNED_PANES_MAX: usize = 256;

pub struct TmuxOutputObserver {
    child: Child,
    log: ChildProcessLog,
    output: BufReader<ChildStdout>,
    line: Vec<u8>,
    command_sent: bool,
    marker_received: bool,
    ready: bool,
    session_id: Vec<u8>,
    scanners: HashMap<TerminalPaneId, TerminalSignalScanner>,
    pane_output: Vec<u8>,
    /// A title set beside an attention signal, reported after it.
    deferred_event: Option<TerminalOutputEvent>,
}

/// The tmux client arguments that attach to `name` in control mode without sizing its windows.
/// The caller runs them with `LC_ALL=C`.
///
/// The client is not read-only: tmux 3.7 refuses `send-keys` whose target client is read-only,
/// and a command run outside tmux targets the most recently active client, which an observer
/// that attached last is. The observer sends no input of its own.
pub(crate) fn observer_arguments(name: &SessionName) -> Vec<String> {
    [
        "-N",
        "-u",
        "-C",
        "attach-session",
        "-f",
        "ignore-size,pause-after=1",
        "-t",
    ]
    .into_iter()
    .map(str::to_owned)
    .chain([super::exact_target(name)])
    .collect()
}

impl TmuxOutputObserver {
    /// Spawns `command`, which runs a tmux client with [`observer_arguments`] directly or through
    /// another program such as `ssh`.
    pub(crate) fn spawn(mut command: Command) -> Result<Self, TerminalActivityInspectionError> {
        command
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
            scanners: HashMap::new(),
            pane_output: Vec::new(),
            deferred_event: None,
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
        let pane_id = super::parse_pane_number(&output[..separator])
            .ok_or(TerminalActivityInspectionError::InvalidOutput)?;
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
        let payload = payload.strip_suffix(b"\n").unwrap_or(payload);
        unescape_control_output(payload, &mut self.pane_output)?;
        let signals = pane_scanner(&mut self.scanners, pane_id).scan(&self.pane_output);
        let title_set = signals.title_set.then_some(TerminalOutputEvent::TitleSet);
        let attention = match signals {
            TerminalSignals {
                notification: Some(notification),
                ..
            } => Some(TerminalOutputEvent::Notification(notification)),
            TerminalSignals { bell: true, .. } => Some(TerminalOutputEvent::Bell),
            TerminalSignals { .. } => None,
        };
        Ok(match attention {
            Some(event) => {
                self.deferred_event = title_set;
                Some(event)
            }
            None => title_set,
        })
    }
}

fn pane_scanner(
    scanners: &mut HashMap<TerminalPaneId, TerminalSignalScanner>,
    pane_id: TerminalPaneId,
) -> &mut TerminalSignalScanner {
    if scanners.len() == SCANNED_PANES_MAX && !scanners.contains_key(&pane_id) {
        let evicted = scanners.keys().next().copied();
        if let Some(evicted) = evicted {
            scanners.remove(&evicted);
        }
    }
    scanners.entry(pane_id).or_default()
}

/// Decodes control-mode output, which escapes a backslash and every byte below a space as a
/// three-digit octal sequence.
fn unescape_control_output(
    escaped: &[u8],
    unescaped: &mut Vec<u8>,
) -> Result<(), TerminalActivityInspectionError> {
    unescaped.clear();
    let mut bytes = escaped.iter();
    while let Some(&byte) = bytes.next() {
        if byte != b'\\' {
            unescaped.push(byte);
            continue;
        }
        let mut value: u8 = 0;
        for _ in 0..3 {
            let digit = bytes
                .next()
                .filter(|digit| (b'0'..=b'7').contains(digit))
                .ok_or(TerminalActivityInspectionError::InvalidOutput)?;
            value = value
                .checked_mul(8)
                .and_then(|value| value.checked_add(digit - b'0'))
                .ok_or(TerminalActivityInspectionError::InvalidOutput)?;
        }
        unescaped.push(value);
    }
    Ok(())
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
        if let Some(event) = self.deferred_event.take() {
            return Ok(event);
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
    use mimux_models::terminal_activity::TerminalNotification;

    use super::*;
    use crate::tmux::private_server::PrivateTmux;

    fn respawn_unselected_pane(private: &PrivateTmux, command: &str) {
        private.command(&["respawn-pane", "-k", "-t", "=work:1.0", command]);
    }

    fn dimensions(private: &PrivateTmux) -> String {
        private.command(&[
            "list-panes",
            "-s",
            "-t",
            "=work",
            "-F",
            "#{pane_id}:#{pane_width}:#{pane_height}",
        ])
    }

    async fn event_within_two_seconds(observer: &mut TmuxOutputObserver) -> TerminalOutputEvent {
        tokio::time::timeout(Duration::from_secs(2), observer.next_event())
            .await
            .unwrap()
            .unwrap()
    }

    #[tokio::test]
    async fn native_observer_reports_only_signals_from_unselected_panes_without_resizing() {
        let Some(private) = PrivateTmux::new() else {
            eprintln!("skipping native tmux observation: tmux is not installed");
            return;
        };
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
        let before = dimensions(&private);
        let (_fixture, client) = private.client();
        let mut observer = client
            .observe_output(&SessionName::try_new("work".to_owned()).unwrap())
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
        assert_eq!(dimensions(&private), before);
        respawn_unselected_pane(
            &private,
            "printf '\\033]0;title\\007new information'; sleep 30",
        );
        assert_eq!(
            event_within_two_seconds(&mut observer).await,
            TerminalOutputEvent::TitleSet
        );
        respawn_unselected_pane(
            &private,
            "printf '\\033]777;notify;Build;done\\033\\\\'; sleep 30",
        );
        assert_eq!(
            event_within_two_seconds(&mut observer).await,
            TerminalOutputEvent::Notification(
                TerminalNotification::from_text("Build", "done").unwrap()
            )
        );
        respawn_unselected_pane(&private, "printf 'done\\a'; sleep 30");
        assert_eq!(
            event_within_two_seconds(&mut observer).await,
            TerminalOutputEvent::Bell
        );
        observer.shutdown().await;
        assert_eq!(private.command(&["list-clients", "-t", "=work"]), "");
        let mut observer = client
            .observe_output(&SessionName::try_new("work".to_owned()).unwrap())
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

    /// tmux refuses `send-keys` while the client it takes as current, the most recently active
    /// one, is read-only, which an observer that attached last is.
    #[tokio::test]
    async fn native_observer_leaves_its_session_open_to_typed_input() {
        use mimux_application::ports::TerminalPaneClient as _;
        use mimux_models::terminal::{TerminalInputText, TerminalPaneInput};

        let Some(private) = PrivateTmux::new() else {
            eprintln!("skipping native tmux observation: tmux is not installed");
            return;
        };
        private.command(&["new-session", "-d", "-s", "work", "cat"]);
        let (_fixture, client) = private.client();
        let mut observer = client
            .observe_output(&SessionName::try_new("work".to_owned()).unwrap())
            .unwrap();
        assert_eq!(
            event_within_two_seconds(&mut observer).await,
            TerminalOutputEvent::Ready
        );
        let pane = private.command(&["list-panes", "-t", "=work", "-F", "#{pane_id}"]);
        let pane = TerminalPaneId::new(pane.trim().trim_start_matches('%').parse().unwrap());
        let input = TerminalPaneInput::try_new(
            Some(TerminalInputText::try_new("typed".to_owned()).unwrap()),
            Vec::new(),
            true,
        )
        .unwrap();

        client.send_input(pane, &input).await.unwrap();

        assert!(
            private
                .command(&["capture-pane", "-p", "-t", "=work:"])
                .contains("typed")
        );
        observer.shutdown().await;
    }

    #[tokio::test]
    async fn observer_skips_startup_replay_and_decodes_each_panes_escaped_output() {
        let (_fixture, executable) = crate::multiplexer::tests::fixture_executable(
            "tmux",
            r"
read -r command
printf '%%output %%1 replay\\007\n%%begin 1 1 0\nmimux-output-observer-ready\n%%end 1 1 0\n'
printf '%%window-renamed @1 title\n%%output %%1 data\\033]0;title\\007\n'
printf '%%extended-output %%2 0 : \\033]777;notify;Build;\n%%output %%1 ring\\007\n'
printf '%%output %%1 \\033]2;both\\007ring\\007\n'
printf '%%extended-output %%2 0 : done \\134o/\\033\\134\n%%output %%1 bad\\9\n'
exec cat
",
        );
        let mut observer = TmuxOutputObserver::spawn(Command::new(executable)).unwrap();
        for expected in [
            TerminalOutputEvent::Ready,
            TerminalOutputEvent::TitleSet,
            TerminalOutputEvent::Bell,
            TerminalOutputEvent::Bell,
            TerminalOutputEvent::TitleSet,
            TerminalOutputEvent::Notification(
                TerminalNotification::from_text("Build", "done \\o/").unwrap(),
            ),
        ] {
            assert_eq!(event_within_two_seconds(&mut observer).await, expected);
        }
        assert!(matches!(
            observer.next_event().await,
            Err(TerminalActivityInspectionError::InvalidOutput)
        ));
        observer.shutdown().await;
    }

    #[tokio::test]
    async fn observer_ends_when_tmux_pauses_its_output() {
        let (_fixture, executable) = crate::multiplexer::tests::fixture_executable(
            "tmux",
            r"
read -r command
printf 'mimux-output-observer-ready\n%%end 1 1 0\n%%pause %%1\n'
exec cat
",
        );
        let mut observer = TmuxOutputObserver::spawn(Command::new(executable)).unwrap();
        assert_eq!(
            event_within_two_seconds(&mut observer).await,
            TerminalOutputEvent::Ready
        );
        assert!(observer.next_event().await.is_err());
        observer.shutdown().await;
    }
}
