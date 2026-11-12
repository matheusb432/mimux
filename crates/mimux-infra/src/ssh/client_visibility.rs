//! Whether a remote attachment's tmux client sizes the host's windows, which its viewer's
//! visibility decides as it does for this machine's attachments: a hidden client is flagged
//! `ignore-size` there.

use std::{process::Command, time::Duration};

use anyhow::Context as _;
use mimux_application::ports::TerminalVisibilityControl;
use mimux_models::{RemoteHost, terminal::TerminalVisibility};

use super::{
    CONNECT_TIMEOUT_SECONDS_LIST, SERVER_ALIVE_OPTIONS, SSH_FAILURE_EXIT_CODE, Ssh, remote_command,
    shown_stderr,
};
use crate::{
    child_process_log::{ChildProcessVerbosity, run_logged_output_within},
    tmux::size_flag,
};

/// Bounds one visibility change, including connecting when no shared connection is open.
const VISIBILITY_DURATION_MAX: Duration = Duration::from_secs(10);

/// The terminal device a remote attachment's tmux client runs on, which names the client to tmux
/// on the host, as the attachment's readiness marker reports it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct RemoteClientTty(String);

impl RemoteClientTty {
    /// Device paths run to a few dozen bytes, such as `/dev/pts/12` or `/dev/ttys004`.
    pub(super) const BYTES_MAX: usize = 255;

    /// Reads what `tty` printed on the host: an absolute device path, or `None` for anything
    /// else, such as `not a tty` or nothing from a host that printed no path.
    pub(super) fn parse(printed: &[u8]) -> Option<Self> {
        let printed = std::str::from_utf8(printed).ok()?.trim();
        let device = printed.starts_with("/dev/")
            && printed.len() <= Self::BYTES_MAX
            && !printed
                .chars()
                .any(|character| character.is_whitespace() || character.is_control());
        device.then(|| Self(printed.to_owned()))
    }

    fn as_str(&self) -> &str {
        &self.0
    }
}

/// Applies a viewer's visibility to a remote attachment by flagging its tmux client on the host.
pub(super) struct RemoteClientVisibility {
    ssh: Ssh,
    host: RemoteHost,
    client: Option<RemoteClientTty>,
}

impl RemoteClientVisibility {
    pub(super) const fn new(ssh: Ssh, host: RemoteHost, client: Option<RemoteClientTty>) -> Self {
        Self { ssh, host, client }
    }
}

impl TerminalVisibilityControl for RemoteClientVisibility {
    fn set_visibility(&self, visibility: TerminalVisibility) -> anyhow::Result<()> {
        let client = self.client.as_ref().with_context(|| {
            format!(
                "{} did not name the attachment's terminal, so its tmux client cannot be flagged",
                self.host
            )
        })?;
        self.ssh
            .set_tmux_client_visibility(&self.host, client, visibility)
    }
}

impl Ssh {
    /// Lets the host's tmux client on `client` stop sizing its windows while hidden, or size them
    /// again once shown, without prompting for credentials. Shares a connection the user's SSH
    /// configuration keeps, as the host's other short commands do.
    fn set_tmux_client_visibility(
        &self,
        host: &RemoteHost,
        client: &RemoteClientTty,
        visibility: TerminalVisibility,
    ) -> anyhow::Result<()> {
        let mut command = Command::new(self.executable);
        command
            .args(["-T", "-o", "BatchMode=yes", "-o"])
            .arg(format!("ConnectTimeout={CONNECT_TIMEOUT_SECONDS_LIST}"))
            .args(SERVER_ALIVE_OPTIONS)
            .arg("--")
            .arg(host.as_ref())
            .arg(remote_command(&[
                "tmux",
                "refresh-client",
                "-t",
                client.as_str(),
                "-f",
                size_flag(visibility),
            ]));
        let output = run_logged_output_within(
            &mut command,
            ChildProcessVerbosity::Info,
            VISIBILITY_DURATION_MAX,
        )
        .with_context(|| format!("running {} for {host}", self.executable))?;
        if output.status.success() {
            return Ok(());
        }
        let stderr = shown_stderr(&output.stderr);
        match output.status.code() {
            Some(SSH_FAILURE_EXIT_CODE) => anyhow::bail!("cannot reach {host}: {stderr}"),
            _ => anyhow::bail!(
                "flagging the tmux client on {host} failed with {}: {stderr}",
                output.status
            ),
        }
    }
}

#[cfg(all(test, unix))]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use super::*;

    #[test]
    fn only_a_device_path_names_the_client() {
        assert_eq!(
            RemoteClientTty::parse(b" /dev/pts/7\n"),
            Some(RemoteClientTty("/dev/pts/7".to_owned()))
        );
        let long = format!("/dev/{}", "p".repeat(RemoteClientTty::BYTES_MAX));
        for printed in [
            &b""[..],
            b"not a tty",
            b"/dev/pts/7 extra",
            b"pts/7",
            b"/dev/\xff",
            long.as_bytes(),
        ] {
            assert_eq!(RemoteClientTty::parse(printed), None, "{printed:?}");
        }
    }
}
