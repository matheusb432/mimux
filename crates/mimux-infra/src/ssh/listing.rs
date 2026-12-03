//! A configured host's sessions and panes as its own Mimux lists them, whichever terminal
//! lifecycle it runs.

use std::{
    process::{ExitStatus, Stdio},
    time::Duration,
};

use anyhow::Context as _;
use mimux_application::ports::terminal_activity_client::TerminalPaneInspection;
use mimux_models::{
    RemoteHost, RemoteHostFailureKind, SessionName, terminal_activity::TerminalPaneId,
};
use mimux_wire::terminal::pane_listing::TERMINAL_PANES_REPEAT_VARIABLE;
use tokio::{
    io::{AsyncReadExt as _, AsyncWriteExt as _},
    process::{Child, ChildStderr, ChildStdin, ChildStdout},
};

use super::{
    CONNECT_TIMEOUT_SECONDS_LIST, LIST_DURATION_MAX, MIMUX_INVALID_INVOCATION_EXIT_CODE,
    MIMUX_UNAVAILABLE_EXIT_CODE, SERVER_ALIVE_OPTIONS, SHELL_COMMAND_NOT_FOUND_EXIT_CODE,
    SSH_FAILURE_EXIT_CODE, Ssh, UNSHARED_CONNECTION_OPTIONS,
    failure::failure_kind,
    frames::{EndedStream, ended_stream},
    remote_command, shown_stderr,
};

/// Bounds one listing a kept command prints, as the other streams bound a frame.
const PANE_LISTING_BYTES_MAX: usize = 1024 * 1024;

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
        Err(listing_failure(
            host,
            action,
            output.status,
            &shown_stderr(&output.stderr),
        ))
    }

    /// Runs `mimux terminal panes --json` on the host on its own connection, without prompting
    /// for credentials, asking it to list again for each line of its input.
    fn pane_listing_command(&self, host: &RemoteHost) -> anyhow::Result<PaneListingCommand> {
        let repeat = format!("{TERMINAL_PANES_REPEAT_VARIABLE}=1");
        let mut command = tokio::process::Command::new(self.executable);
        command
            .arg("-T")
            .args(UNSHARED_CONNECTION_OPTIONS)
            .args(["-o", "BatchMode=yes", "-o"])
            .arg(format!("ConnectTimeout={CONNECT_TIMEOUT_SECONDS_LIST}"))
            .args(SERVER_ALIVE_OPTIONS)
            .arg("--")
            .arg(host.as_ref())
            .arg(remote_command(&[
                "env", &repeat, "mimux", "terminal", "panes", "--json",
            ]))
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
        Ok(PaneListingCommand {
            child,
            input,
            output,
            buffered: Vec::new(),
            errors,
        })
    }
}

/// Explains a listing whose `ssh` exited with `status` after printing `stderr`.
fn listing_failure(
    host: &RemoteHost,
    action: &str,
    status: ExitStatus,
    stderr: &str,
) -> RemoteHostScanError {
    let kind = failure_kind(status.code(), stderr);
    let explanation = match status.code() {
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
        _ => format!("{action} on {host} failed with {status}: {stderr}"),
    };
    RemoteHostScanError::new(kind, explanation)
}

/// One host's panes, listed over an `ssh` kept between listings: the host's
/// `mimux terminal panes --json`, which [`TERMINAL_PANES_REPEAT_VARIABLE`] asks to list again for
/// each line of its input, so a listing after the first costs the host no login. A host whose
/// Mimux predates the variable lists once and ends its command, so each listing there opens a
/// connection. Dropping the listing ends the command on the host, since its input closes; one
/// whose host could not be told ends itself after
/// [`mimux_wire::terminal::pane_listing::TERMINAL_PANES_REQUEST_WAIT_MAX`].
pub struct SshPaneListing {
    ssh: Ssh,
    host: RemoteHost,
    /// The command that answered the last listing.
    kept: Option<PaneListingCommand>,
    /// Bounds a whole listing, with the connection, authentication, and remote command a new
    /// connection takes.
    listing_duration_max: Duration,
}

impl SshPaneListing {
    pub(super) const fn new(ssh: Ssh, host: RemoteHost) -> Self {
        Self {
            ssh,
            host,
            kept: None,
            listing_duration_max: LIST_DURATION_MAX,
        }
    }

    /// Lists every pane of the sessions the host's own Mimux runs, which tells both the sessions
    /// and their activity, without prompting for credentials: over the kept command while it
    /// answers, and over a new one once it ended, whose answer or failure then counts. A command
    /// that does not answer in time or answers what this Mimux cannot read is not kept.
    ///
    /// # Errors
    ///
    /// Explains for the user why the host or its Mimux did not answer.
    pub async fn scan(&mut self) -> Result<Vec<TerminalPaneInspection>, RemoteHostScanError> {
        let deadline = tokio::time::Instant::now() + self.listing_duration_max;
        if let Some(mut kept) = self.kept.take() {
            if let Some(panes) = self.ask(&mut kept, deadline).await? {
                self.kept = Some(kept);
                return Ok(panes);
            }
            tracing::debug!(
                host = %self.host,
                "the kept pane listing ended; listing over a new connection"
            );
        }
        let mut command = self.ssh.pane_listing_command(&self.host).map_err(|error| {
            RemoteHostScanError::new(RemoteHostFailureKind::Other, format!("{error:#}"))
        })?;
        match self.ask(&mut command, deadline).await? {
            Some(panes) => {
                self.kept = Some(command);
                Ok(panes)
            }
            None => Err(command.end_reason(&self.host).await),
        }
    }

    /// Asks `command` for a listing by `deadline`; `None` when it ended without one.
    async fn ask(
        &self,
        command: &mut PaneListingCommand,
        deadline: tokio::time::Instant,
    ) -> Result<Option<Vec<TerminalPaneInspection>>, RemoteHostScanError> {
        let host = &self.host;
        let unreadable = |error: anyhow::Error| {
            RemoteHostScanError::new(
                RemoteHostFailureKind::Other,
                format!("the Mimux on {host} listed panes this Mimux cannot read: {error:#}"),
            )
        };
        tokio::time::timeout_at(deadline, command.list())
            .await
            .map_err(|_| {
                RemoteHostScanError::new(
                    RemoteHostFailureKind::DurationExceeded,
                    format!(
                        "{host} did not answer within {:?}",
                        self.listing_duration_max
                    ),
                )
            })?
            .map_err(unreadable)?
            .map(|sessions| inspections(sessions).map_err(unreadable))
            .transpose()
    }
}

/// One `mimux terminal panes --json` on a host, running on its own connection.
struct PaneListingCommand {
    child: Child,
    input: ChildStdin,
    output: ChildStdout,
    /// What the command printed since the last request.
    buffered: Vec<u8>,
    errors: Option<ChildStderr>,
}

impl PaneListingCommand {
    /// Asks for a listing and reads it; `None` when the command ended without one.
    async fn list(&mut self) -> anyhow::Result<Option<Vec<SessionPanesJson>>> {
        self.buffered.clear();
        // A command that ended takes no request; the end of its output tells.
        let _ = self.input.write_all(b"\n").await;
        let _ = self.input.flush().await;
        loop {
            let mut listings = serde_json::Deserializer::from_slice(&self.buffered)
                .into_iter::<Vec<SessionPanesJson>>();
            match listings.next() {
                Some(Ok(sessions)) => return Ok(Some(sessions)),
                Some(Err(error)) if !error.is_eof() => return Err(error.into()),
                Some(Err(_)) | None => {}
            }
            anyhow::ensure!(
                self.buffered.len() <= PANE_LISTING_BYTES_MAX,
                "a listing exceeds {PANE_LISTING_BYTES_MAX} bytes"
            );
            if self.output.read_buf(&mut self.buffered).await? == 0 {
                anyhow::ensure!(
                    self.buffered.iter().all(u8::is_ascii_whitespace),
                    "its output ended within a listing"
                );
                return Ok(None);
            }
        }
    }

    /// Why the command ended without a listing, as `ssh` or the host's Mimux explained it.
    async fn end_reason(mut self, host: &RemoteHost) -> RemoteHostScanError {
        let EndedStream { status, stderr } =
            ended_stream(&mut self.child, self.errors.take()).await;
        let explanation = match status {
            Some(Ok(status)) if !status.success() => {
                return listing_failure(host, "listing panes", status, &stderr);
            }
            Some(Ok(_)) => format!("the Mimux on {host} ended without listing its panes: {stderr}"),
            Some(Err(error)) => format!("waiting for ssh to {host}: {error}"),
            None => format!("{host} closed its pane listing: {stderr}"),
        };
        RemoteHostScanError::new(RemoteHostFailureKind::Other, explanation)
    }
}

fn inspections(sessions: Vec<SessionPanesJson>) -> anyhow::Result<Vec<TerminalPaneInspection>> {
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

    const WORK_PANES: &str = r#"[{"session_name": "work", "attached_clients": 1, "panes": [
  {"pane_id": "%3", "window_index": 0, "active": true, "pid": 7, "foreground_command": "vim",
   "foreground_shell": false, "current_directory": "/srv", "title": "notes"},
  {"pane_id": "%4", "window_index": 1, "active": false, "pid": 8, "foreground_command": "zsh",
   "foreground_shell": true, "current_directory": null, "title": null}]}]"#;
    /// Lists the panes in `panes` beside it for each line of its input, as a Mimux that repeats
    /// its listing does.
    const REPEATING_MIMUX: &str =
        r#"while read -r request; do cat "$(dirname "$0")/panes"; echo; done"#;

    fn host() -> RemoteHost {
        RemoteHost::try_new("notebook".to_owned()).unwrap()
    }

    fn work() -> SessionName {
        SessionName::try_new("work".to_owned()).unwrap()
    }

    /// Records each argument on its own line and each run in `logins`, then runs `body`.
    fn fake_ssh(body: &str) -> (tempfile::TempDir, Ssh) {
        let (directory, executable) = fixture_executable(
            "ssh",
            &format!(
                "printf '%s\\n' \"$@\" > \"$(dirname \"$0\")/arguments\"\n\
                 echo login >> \"$(dirname \"$0\")/logins\"\n{body}"
            ),
        );
        (directory, Ssh::at(executable))
    }

    /// A listing of `notebook` whose `ssh` runs `body`, with `panes` beside it listing the session
    /// `work`.
    fn pane_listing(body: &str) -> (tempfile::TempDir, SshPaneListing) {
        let (directory, ssh) = fake_ssh(body);
        write_panes(&directory, "work");
        (directory, SshPaneListing::new(ssh, host()))
    }

    fn write_panes(directory: &tempfile::TempDir, session: &str) {
        std::fs::write(
            directory.path().join("panes"),
            format!(
                r#"[{{"session_name":"{session}","panes":[{{"pane_id":"%1","active":true,"foreground_command":"zsh","title":null}}]}}]"#
            ),
        )
        .unwrap();
    }

    fn remote_command(directory: &tempfile::TempDir) -> String {
        std::fs::read_to_string(directory.path().join("arguments"))
            .unwrap()
            .lines()
            .last()
            .unwrap()
            .to_owned()
    }

    fn login_count(directory: &tempfile::TempDir) -> usize {
        std::fs::read_to_string(directory.path().join("logins"))
            .unwrap_or_default()
            .lines()
            .count()
    }

    fn sessions(panes: &[TerminalPaneInspection]) -> Vec<&str> {
        panes
            .iter()
            .map(|pane| pane.session_name.as_ref())
            .collect()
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
        let (directory, ssh) = fake_ssh(&format!("cat <<'JSON'\n{WORK_PANES}\nJSON"));
        let panes = SshPaneListing::new(ssh, host()).scan().await.unwrap();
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
        let arguments = std::fs::read_to_string(directory.path().join("arguments")).unwrap();
        let arguments: Vec<_> = arguments.lines().collect();
        assert!(arguments.contains(&"ControlPath=none"));
        assert_eq!(
            arguments[arguments.len() - 2..],
            [
                "notebook",
                "'env' 'MIMUX_TERMINAL_PANES_REPEAT=1' 'mimux' 'terminal' 'panes' '--json'"
            ]
        );
    }

    #[tokio::test]
    async fn a_host_that_repeats_its_listing_is_asked_again_over_the_same_connection() {
        let (directory, mut listing) = pane_listing(REPEATING_MIMUX);
        assert_eq!(sessions(&listing.scan().await.unwrap()), ["work"]);
        for session in ["notes", "lab"] {
            write_panes(&directory, session);
            assert_eq!(sessions(&listing.scan().await.unwrap()), [session]);
        }
        assert_eq!(login_count(&directory), 1);
    }

    #[tokio::test]
    async fn a_host_that_lists_once_is_asked_over_a_new_connection_each_time() {
        let (directory, mut listing) = pane_listing(r#"cat "$(dirname "$0")/panes""#);
        for session in ["work", "notes", "lab"] {
            write_panes(&directory, session);
            assert_eq!(sessions(&listing.scan().await.unwrap()), [session]);
        }
        assert_eq!(login_count(&directory), 3);
    }

    #[tokio::test]
    async fn a_kept_listing_that_ended_is_asked_again_over_one_new_connection_whose_answer_counts()
    {
        let (directory, mut listing) = pane_listing(
            r#"root=$(dirname "$0")
while read -r request; do
  if test -f "$root/gone"; then
    echo 'ssh: connect to host notebook port 22: No route to host' >&2; exit 255
  fi
  cat "$root/panes"; echo
done"#,
        );
        listing.scan().await.unwrap();
        let gone = directory.path().join("gone");
        std::fs::write(&gone, "").unwrap();
        for logins in [2, 3] {
            let error = listing.scan().await.unwrap_err();
            assert_eq!(error.kind(), RemoteHostFailureKind::NoRoute, "{error}");
            assert_eq!(
                login_count(&directory),
                logins,
                "a listing of a host that does not answer tries one connection"
            );
        }
        std::fs::remove_file(gone).unwrap();
        listing.scan().await.unwrap();
        listing.scan().await.unwrap();
        assert_eq!(login_count(&directory), 4);
    }

    #[tokio::test]
    async fn a_kept_listing_that_stops_answering_fails_in_time_and_is_not_asked_again() {
        let (directory, mut listing) = pane_listing(
            r#"root=$(dirname "$0")
read -r request; cat "$root/panes"; echo
if test -f "$root/silent"; then exec sleep 30; fi
while read -r request; do cat "$root/panes"; echo; done"#,
        );
        let silent = directory.path().join("silent");
        std::fs::write(&silent, "").unwrap();
        listing.scan().await.unwrap();
        listing.listing_duration_max = Duration::from_millis(300);
        let error = listing.scan().await.unwrap_err();
        assert_eq!(
            error.kind(),
            RemoteHostFailureKind::DurationExceeded,
            "{error}"
        );
        listing.listing_duration_max = LIST_DURATION_MAX;
        std::fs::remove_file(silent).unwrap();
        listing.scan().await.unwrap();
        listing.scan().await.unwrap();
        assert_eq!(login_count(&directory), 2);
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
            (
                r#"printf '[{"session_name": "work", "panes": ['"#,
                "its output ended within a listing",
                RemoteHostFailureKind::Other,
            ),
            (
                "printf '['; head -c 1100000 /dev/zero | tr '\\0' ' '; exec sleep 30",
                "a listing exceeds",
                RemoteHostFailureKind::Other,
            ),
            (
                "exit 0",
                "the Mimux on notebook ended without listing its panes",
                RemoteHostFailureKind::Other,
            ),
        ] {
            let (_directory, ssh) = fake_ssh(body);
            let error = SshPaneListing::new(ssh, host()).scan().await.unwrap_err();
            assert!(error.to_string().contains(expected), "{error}");
            assert_eq!(error.kind(), kind, "{error}");
        }
    }
}
