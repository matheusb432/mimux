//! A configured host's tmux activity, inspected and observed through `ssh` with the same tmux
//! commands that serve this machine.

use anyhow::Context as _;
use mimux_application::ports::terminal_activity_client::{
    TerminalActivityClient, TerminalActivityInspectionError, TerminalPaneInspection,
};
use mimux_models::{RemoteHost, SessionName};

use super::{
    CONNECT_TIMEOUT_SECONDS_ATTACH, CONNECT_TIMEOUT_SECONDS_LIST, LIST_DURATION_MAX,
    SERVER_ALIVE_OPTIONS, SSH_FAILURE_EXIT_CODE, Ssh, UNSHARED_CONNECTION_OPTIONS,
    means_no_tmux_server, remote_command, shown_stderr,
};
use crate::tmux::{
    activity::{INSPECTION_ARGUMENTS, parse_output, run_inspection},
    output::{TmuxOutputObserver, observer_arguments},
};

/// The remote words that run a tmux client with `arguments` in the C locale, which `ssh` cannot
/// set through its environment.
fn remote_tmux_command(arguments: impl IntoIterator<Item = impl AsRef<str>>) -> String {
    let arguments: Vec<_> = arguments.into_iter().collect();
    let words = ["env", "LC_ALL=C", "tmux"]
        .into_iter()
        .chain(arguments.iter().map(AsRef::as_ref))
        .collect::<Vec<_>>();
    remote_command(&words)
}

impl Ssh {
    /// Lists every pane of the host's default tmux server, which tells both the sessions it runs
    /// and their activity, without prompting for credentials; a host without a tmux server has
    /// none. Shares a connection the user's SSH configuration keeps.
    ///
    /// # Errors
    ///
    /// Explains for the user why the host or its tmux did not answer.
    pub async fn scan_tmux_panes(
        &self,
        host: &RemoteHost,
    ) -> anyhow::Result<Vec<TerminalPaneInspection>> {
        let mut command = tokio::process::Command::new(self.executable);
        command
            .args(["-T", "-o", "BatchMode=yes", "-o"])
            .arg(format!("ConnectTimeout={CONNECT_TIMEOUT_SECONDS_LIST}"))
            .args(SERVER_ALIVE_OPTIONS)
            .arg("--")
            .arg(host.as_ref())
            .arg(remote_tmux_command(INSPECTION_ARGUMENTS));
        let output = run_inspection(command, LIST_DURATION_MAX, |status, stderr| {
            status.code() == Some(1) && means_no_tmux_server(&shown_stderr(stderr))
        })
        .await
        .map_err(|error| match error {
            TerminalActivityInspectionError::Timeout => {
                anyhow::anyhow!("{host} did not answer within {LIST_DURATION_MAX:?}")
            }
            error => anyhow::Error::new(error).context(format!("running ssh for {host}")),
        })?;
        if output.status.success() {
            return parse_output(&output.stdout)
                .with_context(|| format!("tmux on {host} listed panes this Mimux cannot read"));
        }
        if output.failure_expected {
            return Ok(Vec::new());
        }
        let stderr = shown_stderr(&output.stderr);
        match output.status.code() {
            Some(SSH_FAILURE_EXIT_CODE) => anyhow::bail!("cannot reach {host}: {stderr}"),
            _ => anyhow::bail!(
                "listing tmux panes on {host} failed with {}: {stderr}",
                output.status
            ),
        }
    }

    /// Lists every pane of the host's default tmux server for activity; see
    /// [`Self::scan_tmux_panes`].
    pub async fn inspect_tmux_panes(
        &self,
        host: &RemoteHost,
    ) -> Result<Vec<TerminalPaneInspection>, TerminalActivityInspectionError> {
        self.scan_tmux_panes(host).await.map_err(|error| {
            tracing::debug!(%host, error = format!("{error:#}"), "inspecting remote tmux panes failed");
            TerminalActivityInspectionError::CommandFailed
        })
    }

    /// Attaches a tmux control client that does not size the host's session to it, on its own
    /// connection, so stopping the observer ends the remote client even when it has to be killed.
    pub fn observe_tmux_output(
        &self,
        host: &RemoteHost,
        name: &SessionName,
    ) -> Result<TmuxOutputObserver, TerminalActivityInspectionError> {
        let mut command = tokio::process::Command::new(self.executable);
        command
            .arg("-T")
            .args(UNSHARED_CONNECTION_OPTIONS)
            .args(["-o", "BatchMode=yes", "-o"])
            .arg(format!("ConnectTimeout={CONNECT_TIMEOUT_SECONDS_ATTACH}"))
            .args(SERVER_ALIVE_OPTIONS)
            .arg("--")
            .arg(host.as_ref())
            .arg(remote_tmux_command(observer_arguments(name)));
        TmuxOutputObserver::spawn(command)
    }
}

/// One configured host's tmux sessions as a [`TerminalActivityClient`], so the activity monitor
/// inspects and observes them as it does this machine's.
#[derive(Clone, Debug)]
pub struct SshTmuxActivity {
    ssh: Ssh,
    host: RemoteHost,
}

impl SshTmuxActivity {
    pub(super) const fn new(ssh: Ssh, host: RemoteHost) -> Self {
        Self { ssh, host }
    }

    pub(super) const fn ssh(&self) -> &Ssh {
        &self.ssh
    }

    pub(super) const fn host(&self) -> &RemoteHost {
        &self.host
    }
}

impl TerminalActivityClient for SshTmuxActivity {
    type Observer = TmuxOutputObserver;

    async fn inspect_panes(
        &self,
    ) -> Result<Vec<TerminalPaneInspection>, TerminalActivityInspectionError> {
        self.ssh.inspect_tmux_panes(&self.host).await
    }

    fn observe_output(
        &self,
        name: &SessionName,
    ) -> Result<Self::Observer, TerminalActivityInspectionError> {
        self.ssh.observe_tmux_output(&self.host, name)
    }
}

#[cfg(all(test, unix))]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use std::time::Duration;

    use mimux_application::ports::terminal_activity_client::{
        TerminalOutputEvent, TerminalOutputObserver as _,
    };
    use mimux_models::terminal_activity::TerminalPaneId;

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

    fn arguments(directory: &tempfile::TempDir) -> Vec<String> {
        std::fs::read_to_string(directory.path().join("arguments"))
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    #[tokio::test]
    async fn inspection_lists_the_hosts_panes_in_the_c_locale_on_a_shared_connection() {
        let (directory, ssh) = fake_ssh(r"printf '%%3\twork\t1\tvim\tnotes\n'");
        let panes = ssh.inspect_tmux_panes(&host()).await.unwrap();
        assert_eq!(
            panes,
            [TerminalPaneInspection {
                session_name: work(),
                pane_id: TerminalPaneId::new(3),
                foreground_process_name: "vim".to_owned(),
                displayed: true,
                title: "notes".to_owned(),
            }]
        );
        let arguments = arguments(&directory);
        assert_eq!(arguments[..3], ["-T", "-o", "BatchMode=yes"]);
        assert!(
            !arguments
                .iter()
                .any(|argument| argument == "ControlPath=none")
        );
        assert_eq!(arguments[arguments.len() - 2], "notebook");
        assert!(
            arguments.last().unwrap().starts_with(
                "'env' 'LC_ALL=C' 'tmux' '-N' '-u' 'list-panes' '-a' '-F' '#{pane_id}"
            ),
            "{arguments:?}"
        );
    }

    #[tokio::test]
    async fn scans_explain_why_a_host_did_not_list_its_panes() {
        for (body, explanation) in [
            (
                "echo 'ssh: connect to host notebook port 22: No route to host' >&2; exit 255",
                "cannot reach notebook: ssh: connect to host notebook port 22: No route to host",
            ),
            (
                "echo 'sh: 1: tmux: not found' >&2; exit 127",
                "listing tmux panes on notebook failed with exit status: 127: sh: 1: tmux: not \
                 found",
            ),
        ] {
            let (_directory, ssh) = fake_ssh(body);
            let error = ssh.scan_tmux_panes(&host()).await.unwrap_err();
            assert_eq!(format!("{error:#}"), explanation);
        }
    }

    #[tokio::test]
    async fn only_a_host_without_a_tmux_server_inspects_as_no_panes() {
        let (_directory, ssh) =
            fake_ssh("echo 'no server running on /tmp/tmux-1000/default' >&2; exit 1");
        assert_eq!(ssh.inspect_tmux_panes(&host()).await.unwrap(), []);
        for body in [
            "echo 'ssh: connect to host notebook port 22: No route to host' >&2; exit 255",
            "echo 'sh: 1: tmux: not found' >&2; exit 127",
            "printf 'not a pane\\n'",
        ] {
            let (_directory, ssh) = fake_ssh(body);
            assert!(ssh.inspect_tmux_panes(&host()).await.is_err(), "{body}");
        }
    }

    #[tokio::test]
    async fn observation_attaches_a_control_client_on_its_own_connection() {
        let (directory, ssh) = fake_ssh(
            r"
read -r command
printf 'mimux-output-observer-ready\n%%end 1 1 0\n%%output %%1 ring\\007\n'
exec cat
",
        );
        let mut observer = SshTmuxActivity::new(ssh, host())
            .observe_output(&work())
            .unwrap();
        for expected in [TerminalOutputEvent::Ready, TerminalOutputEvent::Bell] {
            assert_eq!(
                tokio::time::timeout(Duration::from_secs(2), observer.next_event())
                    .await
                    .unwrap()
                    .unwrap(),
                expected
            );
        }
        observer.shutdown().await;
        let arguments = arguments(&directory);
        assert_eq!(arguments[..3], ["-T", "-o", "ControlPath=none"]);
        assert!(arguments.contains(&"BatchMode=yes".to_owned()));
        assert_eq!(
            arguments.last().unwrap(),
            "'env' 'LC_ALL=C' 'tmux' '-N' '-u' '-C' 'attach-session' '-f' \
             'ignore-size,pause-after=1' '-t' '=work'"
        );
    }
}
