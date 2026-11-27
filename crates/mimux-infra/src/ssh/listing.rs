//! A configured host's sessions and panes as its own Mimux lists them, whichever terminal
//! lifecycle it runs.

use anyhow::Context as _;
use mimux_application::ports::terminal_activity_client::TerminalPaneInspection;
use mimux_models::{
    RemoteHost, RemoteHostFailureKind, SessionName, terminal_activity::TerminalPaneId,
};

use super::{
    LIST_DURATION_MAX, MIMUX_INVALID_INVOCATION_EXIT_CODE, MIMUX_UNAVAILABLE_EXIT_CODE,
    SHELL_COMMAND_NOT_FOUND_EXIT_CODE, SSH_FAILURE_EXIT_CODE, Ssh, failure::failure_kind,
    shown_stderr,
};

/// Why a host's listing failed: how, for deciding why the host does not answer, and the
/// explanation for the user.
#[derive(Debug, thiserror::Error)]
#[error("{explanation}")]
pub struct RemoteHostScanError {
    kind: RemoteHostFailureKind,
    explanation: String,
}

impl RemoteHostScanError {
    fn new(kind: RemoteHostFailureKind, explanation: String) -> Self {
        Self { kind, explanation }
    }

    #[must_use]
    pub const fn kind(&self) -> RemoteHostFailureKind {
        self.kind
    }
}

/// One session of `mimux terminal panes --json`, with the fields a scan reads.
#[derive(serde::Deserialize)]
struct SessionPanesJson {
    session_name: String,
    panes: Vec<PaneJson>,
}

#[derive(serde::Deserialize)]
struct PaneJson {
    /// `%` and the pane's number, as the host's Mimux prints it for either lifecycle.
    pane_id: String,
    active: bool,
    foreground_command: String,
    title: Option<String>,
}

impl Ssh {
    /// Lists the sessions the host's own Mimux runs, without prompting for credentials; names
    /// that cannot be Mimux sessions are skipped.
    ///
    /// # Errors
    ///
    /// Explains for the user why the host or its Mimux did not answer.
    pub async fn list_sessions(&self, host: &RemoteHost) -> anyhow::Result<Vec<SessionName>> {
        let stdout = self
            .run_listing(host, &["terminal", "list", "--json"], "listing sessions")
            .await?;
        let names: Vec<String> = serde_json::from_slice(&stdout).with_context(|| {
            format!("the Mimux on {host} listed sessions this Mimux cannot read")
        })?;
        Ok(names
            .into_iter()
            .filter_map(|name| SessionName::try_new(name).ok())
            .collect())
    }

    /// Lists every pane of the sessions the host's own Mimux runs, which tells both the sessions
    /// and their activity, without prompting for credentials. Shares a connection the user's SSH
    /// configuration keeps.
    ///
    /// # Errors
    ///
    /// Explains for the user why the host or its Mimux did not answer.
    pub async fn scan_panes(
        &self,
        host: &RemoteHost,
    ) -> Result<Vec<TerminalPaneInspection>, RemoteHostScanError> {
        let stdout = self
            .run_listing(host, &["terminal", "panes", "--json"], "listing panes")
            .await?;
        parse_panes(&stdout).map_err(|error| {
            RemoteHostScanError::new(
                RemoteHostFailureKind::Other,
                format!("the Mimux on {host} listed panes this Mimux cannot read: {error:#}"),
            )
        })
    }

    async fn run_listing(
        &self,
        host: &RemoteHost,
        arguments: &[&str],
        action: &str,
    ) -> Result<Vec<u8>, RemoteHostScanError> {
        let mut command = self.mimux_command(host, arguments);
        let output = tokio::time::timeout(LIST_DURATION_MAX, command.output())
            .await
            .map_err(|_| {
                RemoteHostScanError::new(
                    RemoteHostFailureKind::DurationExceeded,
                    format!("{host} did not answer within {LIST_DURATION_MAX:?}"),
                )
            })?
            .map_err(|error| {
                RemoteHostScanError::new(
                    RemoteHostFailureKind::Other,
                    format!("running {} for {host}: {error}", self.executable),
                )
            })?;
        if output.status.success() {
            return Ok(output.stdout);
        }
        let stderr = shown_stderr(&output.stderr);
        let kind = failure_kind(output.status.code(), &stderr);
        let explanation = match output.status.code() {
            Some(SSH_FAILURE_EXIT_CODE) => format!("cannot reach {host}: {stderr}"),
            Some(SHELL_COMMAND_NOT_FOUND_EXIT_CODE) => {
                format!("{host} has no mimux on its non-interactive PATH: {stderr}")
            }
            Some(MIMUX_UNAVAILABLE_EXIT_CODE) => {
                format!("the Mimux server on {host} is not running: {stderr}")
            }
            Some(MIMUX_INVALID_INVOCATION_EXIT_CODE) => {
                format!("the Mimux on {host} predates this one; update it there: {stderr}")
            }
            _ => format!("{action} on {host} failed with {}: {stderr}", output.status),
        };
        Err(RemoteHostScanError::new(kind, explanation))
    }
}

fn parse_panes(stdout: &[u8]) -> anyhow::Result<Vec<TerminalPaneInspection>> {
    let sessions: Vec<SessionPanesJson> = serde_json::from_slice(stdout)?;
    let mut inspections = Vec::new();
    for session in sessions {
        let Ok(session_name) = SessionName::try_new(session.session_name) else {
            continue;
        };
        for pane in session.panes {
            let pane_id = pane
                .pane_id
                .strip_prefix('%')
                .and_then(|digits| digits.parse().ok())
                .with_context(|| format!("{:?} is not a pane", pane.pane_id))?;
            inspections.push(TerminalPaneInspection {
                session_name: session_name.clone(),
                pane_id: TerminalPaneId::new(pane_id),
                foreground_process_name: pane.foreground_command,
                displayed: pane.active,
                title: pane.title.unwrap_or_default(),
            });
        }
    }
    Ok(inspections)
}

#[cfg(all(test, unix))]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use super::*;
    use crate::multiplexer::tests::fixture_executable;

    fn host() -> RemoteHost {
        RemoteHost::try_new("notebook".to_owned()).unwrap()
    }

    fn work() -> SessionName {
        SessionName::try_new("work".to_owned()).unwrap()
    }

    /// Records each argument on its own line, then runs `body`.
    fn fake_ssh(body: &str) -> (tempfile::TempDir, Ssh) {
        let (directory, executable) = fixture_executable(
            "ssh",
            &format!("printf '%s\\n' \"$@\" > \"$(dirname \"$0\")/arguments\"\n{body}"),
        );
        (directory, Ssh::at(executable))
    }

    fn remote_command(directory: &tempfile::TempDir) -> String {
        std::fs::read_to_string(directory.path().join("arguments"))
            .unwrap()
            .lines()
            .last()
            .unwrap()
            .to_owned()
    }

    #[tokio::test]
    async fn sessions_are_what_the_hosts_mimux_lists() {
        let (directory, ssh) = fake_ssh(r#"printf '["work", "Not A Session", "notes"]'"#);
        let sessions = ssh.list_sessions(&host()).await.unwrap();
        assert_eq!(
            sessions,
            [work(), SessionName::try_new("notes".to_owned()).unwrap()]
        );
        assert_eq!(
            remote_command(&directory),
            "'mimux' 'terminal' 'list' '--json'"
        );
    }

    #[tokio::test]
    async fn pane_scans_read_the_shown_pane_its_program_and_title() {
        let (directory, ssh) = fake_ssh(
            r#"cat <<'JSON'
[{"session_name": "work", "attached_clients": 1, "panes": [
  {"pane_id": "%3", "window_index": 0, "active": true, "pid": 7, "foreground_command": "vim",
   "foreground_shell": false, "current_directory": "/srv", "title": "notes"},
  {"pane_id": "%4", "window_index": 1, "active": false, "pid": 8, "foreground_command": "zsh",
   "foreground_shell": true, "current_directory": null, "title": null}]}]
JSON"#,
        );
        let panes = ssh.scan_panes(&host()).await.unwrap();
        let pane = |id, process: &str, displayed, title: &str| TerminalPaneInspection {
            session_name: work(),
            pane_id: TerminalPaneId::new(id),
            foreground_process_name: process.to_owned(),
            displayed,
            title: title.to_owned(),
        };
        assert_eq!(
            panes,
            [pane(3, "vim", true, "notes"), pane(4, "zsh", false, "")]
        );
        assert_eq!(
            remote_command(&directory),
            "'mimux' 'terminal' 'panes' '--json'"
        );
    }

    #[tokio::test]
    async fn listing_failures_say_whether_the_host_or_its_mimux_did_not_answer_and_how() {
        for (body, expected, kind) in [
            (
                "echo 'ssh: connect to host notebook port 22: No route to host' >&2; exit 255",
                "cannot reach notebook: ssh: connect to host notebook port 22: No route to host",
                RemoteHostFailureKind::NoRoute,
            ),
            (
                "echo 'ssh: connect to host notebook port 22: Connection timed out' >&2; exit 255",
                "cannot reach notebook",
                RemoteHostFailureKind::ConnectTimedOut,
            ),
            (
                "echo 'zsh: command not found: mimux' >&2; exit 127",
                "notebook has no mimux on its non-interactive PATH",
                RemoteHostFailureKind::MimuxMissing,
            ),
            (
                "echo 'mimux: server is not running' >&2; exit 5",
                "the Mimux server on notebook is not running",
                RemoteHostFailureKind::MimuxServerStopped,
            ),
            (
                "echo \"error: unrecognized subcommand 'panes'\" >&2; exit 2",
                "the Mimux on notebook predates this one",
                RemoteHostFailureKind::MimuxOutdated,
            ),
            (
                "printf 'not json'",
                "listed panes this Mimux cannot read",
                RemoteHostFailureKind::Other,
            ),
        ] {
            let (_directory, ssh) = fake_ssh(body);
            let error = ssh.scan_panes(&host()).await.unwrap_err();
            assert!(error.to_string().contains(expected), "{error}");
            assert_eq!(error.kind(), kind, "{error}");
        }
    }
}
