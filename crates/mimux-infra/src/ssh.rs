//! Mimux on other hosts through the `ssh` executable and the user's SSH configuration.
//!
//! `ssh` joins the remote command's words with spaces for the remote login shell, so each word
//! is quoted here. Unquoted, zsh expands `=name` to a command path.

use std::{process::Stdio, time::Duration};

use anyhow::Context as _;
use mimux_application::ports::{
    RemoteHostClient, RemoteHostCommandError, RemoteHostUnreachable, RemoteProjectUploadError,
    RemoteScratchSessionError, terminal_activity_client::TerminalPaneInspection,
};
use mimux_models::{
    ProjectId, ProjectPath, RemoteHost, ScratchSessionBase, SessionName, UploadFileBytes,
    UploadFileName, files::AbsoluteFilePath,
};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

mod activity_watch;
mod agents;
mod failure;
mod frames;
mod host_activity;
mod listing;
mod terminal_relay;
mod workspace;

pub use activity_watch::SshActivityWatch;
pub use agents::{AgentWatchSync, SshAgentsObserver};
pub use host_activity::SshHostActivity;
pub use listing::RemoteHostScanError;
pub use terminal_relay::{
    SshTerminalRelay, SshTerminalRelayEnd, SshTerminalRelayEndKind, SshTerminalRelayInput,
    SshTerminalRelayOutput,
};
pub use workspace::{SshWorkspaceObserver, WorkspaceWatchEnd};

/// Bounds connection setup, so an unreachable host fails fast instead of waiting for TCP.
const CONNECT_TIMEOUT_SECONDS_LIST: u32 = 5;
const CONNECT_TIMEOUT_SECONDS_ATTACH: u64 = 10;
/// Bounds a whole listing, including authentication and the remote command.
const LIST_DURATION_MAX: Duration = Duration::from_secs(10);
/// Bounds reading the user's configuration for a host, which `ssh` does without connecting.
const CONFIGURATION_READ_DURATION_MAX: Duration = Duration::from_secs(2);
/// Bounds a whole command of the host's Mimux, which also waits for its server.
const MIMUX_COMMAND_DURATION_MAX: Duration = Duration::from_secs(20);
/// Bounds a whole upload, including sending the file, below the five minutes clients allow it.
const MIMUX_UPLOAD_DURATION_MAX: Duration = Duration::from_secs(240);
/// Bounds a whole forwarded request, whose reply can carry a file as large as an upload.
const MIMUX_FORWARD_DURATION_MAX: Duration = MIMUX_UPLOAD_DURATION_MAX;
/// Bounds a forwarded reply above the largest file the host's Mimux reads and its highlighting.
const MIMUX_FORWARD_REPLY_BYTES_MAX: u64 = 128 * 1024 * 1024;
/// Gives a stream its own connection. When a client sharing a connection is killed abruptly, the
/// shared connection survives it and Tailscale SSH keeps the remote command running.
const UNSHARED_CONNECTION_OPTIONS: [&str; 2] = ["-o", "ControlPath=none"];
/// Detects a vanished host within about 90 seconds instead of TCP's much longer timeout, while an
/// idle connection on a metered link sends a probe only every 30 seconds. A connection shared
/// through `ControlMaster` uses the options of the client that started it. Terminal relays use
/// shorter ones of their own.
const SERVER_ALIVE_OPTIONS: [&str; 4] = [
    "-o",
    "ServerAliveInterval=30",
    "-o",
    "ServerAliveCountMax=3",
];
/// The exit status `ssh` reserves for its own failures, such as a lost connection.
pub const SSH_FAILURE_EXIT_CODE: i32 = 255;
/// The exit status Mimux commands report for an invalid invocation, as its argument parser
/// reports one it cannot parse.
const MIMUX_INVALID_INVOCATION_EXIT_CODE: i32 = 2;
/// The exit status Mimux commands report for a conflicting request.
const MIMUX_CONFLICT_EXIT_CODE: i32 = 4;
/// The exit status Mimux commands report when their server cannot be reached.
const MIMUX_UNAVAILABLE_EXIT_CODE: i32 = 5;
/// The exit status Mimux commands report for a missing session.
const MIMUX_NOT_FOUND_EXIT_CODE: i32 = 6;
/// Mimux commands begin their own error messages with this prefix, unlike its argument parser.
const MIMUX_ERROR_PREFIX: &str = "mimux: ";
/// The exit status a POSIX shell reports for a command it cannot find.
const SHELL_COMMAND_NOT_FOUND_EXIT_CODE: i32 = 127;
const STDERR_BYTES_SHOWN_MAX: usize = 512;

#[derive(Clone, Copy, Debug)]
pub struct Ssh {
    executable: &'static str,
}

impl Default for Ssh {
    fn default() -> Self {
        Self { executable: "ssh" }
    }
}

impl Ssh {
    #[cfg(test)]
    const fn at(executable: &'static str) -> Self {
        Self { executable }
    }

    /// Creates a project's session through the host's own Mimux, which knows where the project
    /// lives there and how its sessions start, without prompting for credentials. The host's Mimux
    /// answers as not found for a project it has no checkout of, or no active project with the ID.
    pub async fn create_project_session(
        &self,
        host: &RemoteHost,
        project: &ProjectId,
        session: &SessionName,
    ) -> Result<(), RemoteHostCommandError> {
        let output = self
            .run_mimux(
                host,
                &["project", "sessions", project.as_ref(), session.as_ref()],
            )
            .await
            .map_err(RemoteHostCommandError::Failed)?;
        if output.status.success() {
            return Ok(());
        }
        let stderr = shown_stderr(&output.stderr);
        if output.status.code() == Some(MIMUX_NOT_FOUND_EXIT_CODE) {
            return Err(RemoteHostCommandError::CheckoutMissing(format!(
                "{host} cannot start {project}'s sessions: {}",
                stderr.trim_prefix(MIMUX_ERROR_PREFIX)
            )));
        }
        Err(
            match host_unreachable(host, output.status.code(), &stderr) {
                Some(unreachable) => RemoteHostCommandError::Unreachable(unreachable),
                None => RemoteHostCommandError::Failed(anyhow::anyhow!(
                    "creating {session} on {host} failed: {stderr}"
                )),
            },
        )
    }

    /// Starts a session outside every project through the host's own Mimux, which places it in
    /// `directory` there or else the home directory there and prints the name it took, without
    /// prompting for credentials. Only a directory adds `--dir`, so hosts that predate it still
    /// start sessions in their home directory.
    pub async fn start_scratch_session(
        &self,
        host: &RemoteHost,
        base: &ScratchSessionBase,
        directory: Option<&ProjectPath>,
    ) -> Result<SessionName, RemoteScratchSessionError> {
        let directory_text = directory.map(ToString::to_string);
        let mut words = vec!["terminal", "scratch", base.as_session_name().as_ref()];
        if let Some(directory_text) = &directory_text {
            words.extend(["--dir", directory_text]);
        }
        let output = self
            .run_mimux(host, &words)
            .await
            .map_err(RemoteScratchSessionError::Failed)?;
        if !output.status.success() {
            return Err(scratch_failure(
                host,
                base,
                directory,
                output.status.code(),
                &shown_stderr(&output.stderr),
            ));
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        let name = stdout.lines().last().unwrap_or_default().trim();
        SessionName::try_new(name.to_owned())
            .with_context(|| {
                format!(
                    "the Mimux on {host} started a {base} session without naming it: {stdout:?}"
                )
            })
            .map_err(RemoteScratchSessionError::Failed)
    }

    /// Ends a session through the host's own Mimux, which also closes its saved tabs there;
    /// false when the host has neither the session nor a tab for it.
    pub async fn delete_session(
        &self,
        host: &RemoteHost,
        session: &SessionName,
    ) -> Result<bool, RemoteHostCommandError> {
        let output = self
            .run_mimux(host, &["terminal", "delete", session.as_ref()])
            .await
            .map_err(RemoteHostCommandError::Failed)?;
        if output.status.success() {
            return Ok(true);
        }
        let code = output.status.code();
        if code == Some(MIMUX_NOT_FOUND_EXIT_CODE) {
            return Ok(false);
        }
        let stderr = shown_stderr(&output.stderr);
        Err(match host_unreachable(host, code, &stderr) {
            Some(unreachable) => RemoteHostCommandError::Unreachable(unreachable),
            None => RemoteHostCommandError::Failed(anyhow::anyhow!(
                "deleting {session} on {host} failed: {stderr}"
            )),
        })
    }

    /// Writes a file into the current upload destination of the host's project through the
    /// host's own Mimux, which reads it from its input and reports where it stored it, without
    /// prompting for credentials.
    pub async fn upload_project_file(
        &self,
        host: &RemoteHost,
        project: &ProjectId,
        file_name: &UploadFileName,
        file_bytes: &UploadFileBytes,
    ) -> Result<AbsoluteFilePath, RemoteProjectUploadError> {
        // The attached form keeps a name that starts with `-` from reading as an option.
        let name = format!("--name={}", file_name.as_str());
        let mut command = self.mimux_command(
            host,
            &["project", "upload", project.as_ref(), "-", &name, "--json"],
        );
        command.stdin(Stdio::piped());
        let upload = async {
            let mut child = command
                .spawn()
                .with_context(|| format!("running {} for {host}", self.executable))?;
            let mut input = child.stdin.take().context("ssh has no input pipe")?;
            let write_input = async move {
                let written = input.write_all(file_bytes.as_slice()).await;
                drop(input);
                written
            };
            let (written, output) = tokio::join!(write_input, child.wait_with_output());
            anyhow::Ok((
                written,
                output.with_context(|| format!("waiting for ssh to {host}"))?,
            ))
        };
        let (written, output) = tokio::time::timeout(MIMUX_UPLOAD_DURATION_MAX, upload)
            .await
            .map_err(|_| {
                RemoteProjectUploadError::Unavailable(format!(
                    "{host} did not finish the upload within {MIMUX_UPLOAD_DURATION_MAX:?}"
                ))
            })?
            .map_err(RemoteProjectUploadError::Failed)?;
        if !output.status.success() {
            return Err(upload_failure(
                host,
                output.status.code(),
                &shown_stderr(&output.stderr),
            ));
        }
        // A failed send ends the host's input early, so a host that still succeeded stored only
        // part of the file. One that failed explained why above, and its exit broke the pipe.
        written
            .with_context(|| format!("sending the file to {host}"))
            .map_err(RemoteProjectUploadError::Failed)?;
        serde_json::from_slice::<UploadedFileJson>(&output.stdout)
            .context("its output is not an upload report")
            .and_then(|uploaded| Ok(AbsoluteFilePath::try_new(uploaded.path)?))
            .with_context(|| format!("the Mimux on {host} stored the file without naming it"))
            .map_err(RemoteProjectUploadError::Failed)
    }

    /// Relays `request`, the encoding of one `method` request, to the host's own Mimux, which
    /// answers it as its server answers this machine's requests, and returns the encoded
    /// `HostForwardReply` it printed.
    pub async fn forward_request(
        &self,
        host: &RemoteHost,
        method: &str,
        request: &[u8],
    ) -> Result<Vec<u8>, HostForwardError> {
        let mut command = self.mimux_command(host, &["forward", method]);
        command.stdin(Stdio::piped());
        let forward = async {
            let mut child = command
                .spawn()
                .with_context(|| format!("running {} for {host}", self.executable))?;
            let mut input = child.stdin.take().context("ssh has no input pipe")?;
            let output = child.stdout.take().context("ssh has no output pipe")?;
            let mut errors = child.stderr.take().context("ssh has no error pipe")?;
            let write_input = async move {
                let written = input.write_all(request).await;
                drop(input);
                written
            };
            let mut output = output.take(MIMUX_FORWARD_REPLY_BYTES_MAX + 1);
            let mut reply = Vec::new();
            let mut stderr = Vec::new();
            let (written, read, read_errors) = tokio::join!(
                write_input,
                output.read_to_end(&mut reply),
                errors.read_to_end(&mut stderr),
            );
            read.with_context(|| format!("reading the reply from {host}"))?;
            read_errors.with_context(|| format!("reading errors from {host}"))?;
            // Dropping the child kills a host still writing past the bound.
            anyhow::ensure!(
                u64::try_from(reply.len())? <= MIMUX_FORWARD_REPLY_BYTES_MAX,
                "{host} replied with more than {MIMUX_FORWARD_REPLY_BYTES_MAX} bytes"
            );
            let status = child
                .wait()
                .await
                .with_context(|| format!("waiting for ssh to {host}"))?;
            anyhow::Ok((written, reply, stderr, status))
        };
        let (written, reply, stderr, status) =
            tokio::time::timeout(MIMUX_FORWARD_DURATION_MAX, forward)
                .await
                .map_err(|_| {
                    HostForwardError::Unavailable(format!(
                        "{host} did not answer within {MIMUX_FORWARD_DURATION_MAX:?}"
                    ))
                })?
                .map_err(HostForwardError::Failed)?;
        if !status.success() {
            return Err(forward_failure(host, status.code(), &shown_stderr(&stderr)));
        }
        // A failed send ends the host's input early, so a host that still succeeded answered only
        // part of the request.
        written
            .with_context(|| format!("sending the request to {host}"))
            .map_err(HostForwardError::Failed)?;
        Ok(reply)
    }

    /// The name or address the user's SSH configuration connects to for `host`, which `ssh`
    /// resolves without connecting.
    pub async fn configured_hostname(&self, host: &RemoteHost) -> anyhow::Result<String> {
        let output = tokio::time::timeout(
            CONFIGURATION_READ_DURATION_MAX,
            tokio::process::Command::new(self.executable)
                .args(["-G", "--", host.as_ref()])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(true)
                .output(),
        )
        .await
        .with_context(|| {
            format!("ssh did not read the configuration for {host} within {CONFIGURATION_READ_DURATION_MAX:?}")
        })?
        .with_context(|| format!("running {} -G for {host}", self.executable))?;
        anyhow::ensure!(
            output.status.success(),
            "reading the ssh configuration for {host} failed: {}",
            shown_stderr(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .find_map(|line| line.strip_prefix("hostname "))
            .map(|hostname| hostname.trim().to_owned())
            .filter(|hostname| !hostname.is_empty())
            .with_context(|| format!("the ssh configuration for {host} names no hostname"))
    }

    /// Runs a command of the host's Mimux without prompting for credentials.
    async fn run_mimux(
        &self,
        host: &RemoteHost,
        arguments: &[&str],
    ) -> anyhow::Result<std::process::Output> {
        let mut command = self.mimux_command(host, arguments);
        tokio::time::timeout(MIMUX_COMMAND_DURATION_MAX, command.output())
            .await
            .with_context(|| {
                format!("{host} did not answer within {MIMUX_COMMAND_DURATION_MAX:?}")
            })?
            .with_context(|| format!("running {} for {host}", self.executable))
    }

    /// Prepares a command of the host's Mimux without input, collecting its output.
    fn mimux_command(&self, host: &RemoteHost, arguments: &[&str]) -> tokio::process::Command {
        let remote_words = std::iter::once("mimux")
            .chain(arguments.iter().copied())
            .collect::<Vec<_>>();
        let mut command = tokio::process::Command::new(self.executable);
        command
            .args(["-T", "-o", "BatchMode=yes", "-o"])
            .arg(format!("ConnectTimeout={CONNECT_TIMEOUT_SECONDS_LIST}"))
            .args(SERVER_ALIVE_OPTIONS)
            .arg("--")
            .arg(host.as_ref())
            .arg(remote_command(&remote_words))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        command
    }
}

/// Other hosts' Mimux, reached through `ssh` from the server.
#[derive(Clone, Debug, Default)]
pub struct SshRemoteHosts {
    ssh: Ssh,
}

impl SshRemoteHosts {
    /// Relays an encoded `method` request to the host's own Mimux; see [`Ssh::forward_request`].
    ///
    /// # Errors
    ///
    /// Returns an error when the host or its Mimux cannot answer.
    pub async fn forward_request(
        &self,
        host: &RemoteHost,
        method: &str,
        request: &[u8],
    ) -> Result<Vec<u8>, HostForwardError> {
        self.ssh.forward_request(host, method, request).await
    }

    /// Lists every pane of `host`'s sessions; see [`Ssh::scan_panes`].
    ///
    /// # Errors
    ///
    /// Explains for the user why the host or its Mimux did not answer, and says how.
    pub async fn scan_panes(
        &self,
        host: &RemoteHost,
    ) -> Result<Vec<TerminalPaneInspection>, RemoteHostScanError> {
        self.ssh.scan_panes(host).await
    }

    /// The name or address `host` connects to; see [`Ssh::configured_hostname`].
    ///
    /// # Errors
    ///
    /// Returns an error when `ssh` cannot read the configuration or it names no hostname.
    pub async fn configured_hostname(&self, host: &RemoteHost) -> anyhow::Result<String> {
        self.ssh.configured_hostname(host).await
    }

    /// Follows `host`'s terminal activity through its own Mimux.
    #[must_use]
    pub fn host_activity(&self, host: RemoteHost) -> SshHostActivity {
        SshHostActivity::new(self.ssh, host)
    }

    /// Starts a terminal relay to `host`'s own Mimux; see [`Ssh::relay_terminal`].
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
        self.ssh.relay_terminal(host)
    }
}

impl RemoteHostClient for SshRemoteHosts {
    async fn list_sessions(&self, host: &RemoteHost) -> anyhow::Result<Vec<SessionName>> {
        self.ssh.list_sessions(host).await
    }

    async fn create_project_session(
        &self,
        host: &RemoteHost,
        project: &ProjectId,
        session: &SessionName,
    ) -> Result<(), RemoteHostCommandError> {
        self.ssh
            .create_project_session(host, project, session)
            .await
    }

    async fn start_scratch_session(
        &self,
        host: &RemoteHost,
        base: &ScratchSessionBase,
        directory: Option<&ProjectPath>,
    ) -> Result<SessionName, RemoteScratchSessionError> {
        self.ssh.start_scratch_session(host, base, directory).await
    }

    async fn delete_session(
        &self,
        host: &RemoteHost,
        session: &SessionName,
    ) -> Result<bool, RemoteHostCommandError> {
        self.ssh.delete_session(host, session).await
    }

    async fn upload_project_file(
        &self,
        host: &RemoteHost,
        project: &ProjectId,
        file_name: &UploadFileName,
        file_bytes: &UploadFileBytes,
    ) -> Result<AbsoluteFilePath, RemoteProjectUploadError> {
        self.ssh
            .upload_project_file(host, project, file_name, file_bytes)
            .await
    }
}

/// The part of `mimux project upload --json`'s report that names the stored file.
#[derive(serde::Deserialize)]
struct UploadedFileJson {
    path: String,
}

/// Classifies why the host's Mimux did not store an upload from its exit status.
fn upload_failure(host: &RemoteHost, code: Option<i32>, stderr: &str) -> RemoteProjectUploadError {
    let explanation = stderr.strip_prefix(MIMUX_ERROR_PREFIX);
    let refusal = || {
        format!(
            "the Mimux on {host} refused the upload: {}",
            explanation.unwrap_or(stderr)
        )
    };
    if let Some(unreachable) = host_unreachable(host, code, stderr) {
        return RemoteProjectUploadError::Unreachable(unreachable);
    }
    match code {
        Some(MIMUX_UNAVAILABLE_EXIT_CODE) => RemoteProjectUploadError::Unavailable(format!(
            "the Mimux on {host} is unavailable: {}",
            explanation.unwrap_or(stderr)
        )),
        Some(MIMUX_NOT_FOUND_EXIT_CODE) => RemoteProjectUploadError::NotFound(refusal()),
        Some(MIMUX_CONFLICT_EXIT_CODE) => RemoteProjectUploadError::Refused(refusal()),
        Some(MIMUX_INVALID_INVOCATION_EXIT_CODE) if explanation.is_some() => {
            RemoteProjectUploadError::Refused(refusal())
        }
        Some(MIMUX_INVALID_INVOCATION_EXIT_CODE) => RemoteProjectUploadError::Unsupported(format!(
            "the Mimux on {host} predates uploads from standard input; update it there: {}",
            stderr.lines().next().unwrap_or_default()
        )),
        Some(SHELL_COMMAND_NOT_FOUND_EXIT_CODE) => RemoteProjectUploadError::Unsupported(format!(
            "{host} has no mimux on its non-interactive PATH: {stderr}"
        )),
        _ => RemoteProjectUploadError::Failed(anyhow::anyhow!(
            "uploading to {host} failed: {stderr}"
        )),
    }
}

/// Classifies why the host's Mimux did not start a session outside every project from its exit
/// status. Its argument parser rejecting the invocation means the host predates `--dir` when
/// one was passed, and `terminal scratch` otherwise.
fn scratch_failure(
    host: &RemoteHost,
    base: &ScratchSessionBase,
    directory: Option<&ProjectPath>,
    code: Option<i32>,
    stderr: &str,
) -> RemoteScratchSessionError {
    let explanation = stderr.trim_prefix(MIMUX_ERROR_PREFIX);
    match code {
        Some(SSH_FAILURE_EXIT_CODE) => {
            RemoteScratchSessionError::Unavailable(format!("cannot reach {host}: {stderr}"))
        }
        Some(MIMUX_UNAVAILABLE_EXIT_CODE) => RemoteScratchSessionError::Unavailable(format!(
            "the Mimux on {host} is unavailable: {explanation}"
        )),
        Some(MIMUX_INVALID_INVOCATION_EXIT_CODE) if !stderr.starts_with(MIMUX_ERROR_PREFIX) => {
            let feature = if directory.is_some() {
                "starting sessions in a directory"
            } else {
                "scratch sessions"
            };
            RemoteScratchSessionError::Unsupported(format!(
                "the Mimux on {host} predates {feature}; update it there: {}",
                stderr.lines().next().unwrap_or_default()
            ))
        }
        Some(MIMUX_INVALID_INVOCATION_EXIT_CODE | MIMUX_CONFLICT_EXIT_CODE) => {
            RemoteScratchSessionError::Refused(format!(
                "the Mimux on {host} refused a {base} session: {explanation}"
            ))
        }
        Some(SHELL_COMMAND_NOT_FOUND_EXIT_CODE) => RemoteScratchSessionError::Unsupported(format!(
            "{host} has no mimux on its non-interactive PATH: {stderr}"
        )),
        _ => RemoteScratchSessionError::Failed(anyhow::anyhow!(
            "starting a {base} session on {host} failed: {stderr}"
        )),
    }
}

/// Why another host's Mimux did not answer a forwarded request. Each message explains it for the
/// user.
#[derive(Debug, thiserror::Error)]
pub enum HostForwardError {
    #[error(transparent)]
    Unreachable(RemoteHostUnreachable),
    /// The host's Mimux server is not running, or the host did not answer in time.
    #[error("{0}")]
    Unavailable(String),
    /// The host has no Mimux, or one that predates forwarded requests.
    #[error("{0}")]
    Unsupported(String),
    #[error(transparent)]
    Failed(anyhow::Error),
}

/// Classifies why the host's Mimux did not answer a forwarded request from its exit status.
fn forward_failure(host: &RemoteHost, code: Option<i32>, stderr: &str) -> HostForwardError {
    if let Some(unreachable) = host_unreachable(host, code, stderr) {
        return HostForwardError::Unreachable(unreachable);
    }
    match code {
        Some(MIMUX_UNAVAILABLE_EXIT_CODE) => HostForwardError::Unavailable(format!(
            "the Mimux on {host} is unavailable: {}",
            stderr.trim_prefix(MIMUX_ERROR_PREFIX)
        )),
        Some(MIMUX_INVALID_INVOCATION_EXIT_CODE) if !stderr.starts_with(MIMUX_ERROR_PREFIX) => {
            HostForwardError::Unsupported(format!(
                "the Mimux on {host} predates forwarded requests; update it there: {}",
                stderr.lines().next().unwrap_or_default()
            ))
        }
        Some(SHELL_COMMAND_NOT_FOUND_EXIT_CODE) => HostForwardError::Unsupported(format!(
            "{host} has no mimux on its non-interactive PATH: {stderr}"
        )),
        _ => HostForwardError::Failed(anyhow::anyhow!(
            "forwarding a request to {host} failed: {stderr}"
        )),
    }
}

/// `ssh`'s own failure to reach `host`, which it reports by exiting with
/// [`SSH_FAILURE_EXIT_CODE`] after printing `stderr`; `None` for a failure of the host's Mimux.
fn host_unreachable(
    host: &RemoteHost,
    code: Option<i32>,
    stderr: &str,
) -> Option<RemoteHostUnreachable> {
    (code == Some(SSH_FAILURE_EXIT_CODE)).then(|| RemoteHostUnreachable {
        failure: failure::failure_kind(code, stderr),
        reason: format!("cannot reach {host}: {stderr}"),
    })
}

/// Single-quotes each word for the remote login shell.
pub(crate) fn remote_command(words: &[&str]) -> String {
    words
        .iter()
        .map(|word| format!("'{}'", word.replace('\'', r"'\''")))
        .collect::<Vec<_>>()
        .join(" ")
}

fn shown_stderr(stderr: &[u8]) -> String {
    let stderr = String::from_utf8_lossy(stderr);
    let mut shown = stderr.trim().to_owned();
    if shown.len() > STDERR_BYTES_SHOWN_MAX {
        let mut end = STDERR_BYTES_SHOWN_MAX;
        while !shown.is_char_boundary(end) {
            end -= 1;
        }
        shown.truncate(end);
        shown.push('…');
    }
    shown
}

#[cfg(all(test, unix))]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use mimux_models::RemoteHostFailureKind;

    use super::*;
    use crate::multiplexer::tests::fixture_executable;

    fn host() -> RemoteHost {
        RemoteHost::try_new("notebook".to_owned()).unwrap()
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
    async fn listing_quotes_the_remote_command_and_keeps_valid_session_names() {
        let (directory, ssh) = fake_ssh(r#"printf '["alpha", "alpha-2", "bad.name"]'"#);
        let sessions = ssh.list_sessions(&host()).await.unwrap();
        assert_eq!(
            sessions.iter().map(AsRef::as_ref).collect::<Vec<&str>>(),
            ["alpha", "alpha-2"]
        );
        assert_eq!(
            arguments(&directory),
            [
                "-T",
                "-o",
                "BatchMode=yes",
                "-o",
                "ConnectTimeout=5",
                "-o",
                "ServerAliveInterval=30",
                "-o",
                "ServerAliveCountMax=3",
                "--",
                "notebook",
                "'mimux' 'terminal' 'list' '--json'",
            ]
        );
    }

    #[tokio::test]
    async fn a_hosts_configured_hostname_is_what_ssh_resolves_without_connecting() {
        let (directory, ssh) =
            fake_ssh("printf 'user lab-user\\nhostname build-box.example.lan\\nport 22\\n'");
        assert_eq!(
            ssh.configured_hostname(&host()).await.unwrap(),
            "build-box.example.lan"
        );
        assert_eq!(arguments(&directory), ["-G", "--", "notebook"]);

        let (_directory, ssh) = fake_ssh("echo 'Bad configuration option' >&2; exit 255");
        let error = ssh.configured_hostname(&host()).await.unwrap_err();
        assert!(
            format!("{error:#}").contains("Bad configuration option"),
            "{error:#}"
        );
    }

    #[tokio::test]
    async fn the_remote_shell_reads_each_quoted_word_literally() {
        let output = tokio::process::Command::new("sh")
            .args([
                "-c",
                &format!(
                    "printf '%s\\n' {}",
                    remote_command(&["#{a}", "=b", "c'd", "e f"])
                ),
            ])
            .output()
            .await
            .unwrap();
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            "#{a}\n=b\nc'd\ne f\n"
        );
    }

    #[tokio::test]
    async fn creation_runs_the_hosts_mimux_for_the_project_session() {
        let (directory, ssh) = fake_ssh("");
        ssh.create_project_session(
            &host(),
            &ProjectId::try_new("ALP".to_owned()).unwrap(),
            &SessionName::try_new("alpha-2".to_owned()).unwrap(),
        )
        .await
        .unwrap();
        let arguments = arguments(&directory);
        assert_eq!(
            arguments[arguments.len() - 2..],
            ["notebook", "'mimux' 'project' 'sessions' 'ALP' 'alpha-2'"]
        );
        assert!(arguments.contains(&"BatchMode=yes".to_owned()));
    }

    #[tokio::test]
    async fn creation_failures_report_the_hosts_explanation() {
        let (_directory, ssh) =
            fake_ssh("echo 'error: Mimux server is not running on port 7681' >&2; exit 1");
        let error = ssh
            .create_project_session(
                &host(),
                &ProjectId::try_new("ALP".to_owned()).unwrap(),
                &SessionName::try_new("alpha".to_owned()).unwrap(),
            )
            .await
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            "creating alpha on notebook failed: error: Mimux server is not running on port 7681"
        );
    }

    #[tokio::test]
    async fn a_host_without_the_projects_checkout_refuses_its_session_as_missing() {
        let (_directory, ssh) = fake_ssh(
            "echo 'mimux: project ALP has no checkout at /srv/alpha on notebook' >&2; exit 6",
        );
        let error = ssh
            .create_project_session(
                &host(),
                &ProjectId::try_new("ALP".to_owned()).unwrap(),
                &SessionName::try_new("alpha".to_owned()).unwrap(),
            )
            .await
            .unwrap_err();
        assert!(
            matches!(error, RemoteHostCommandError::CheckoutMissing(_)),
            "{error:?}"
        );
        assert_eq!(
            error.to_string(),
            "notebook cannot start ALP's sessions: project ALP has no checkout at /srv/alpha on notebook"
        );
    }

    #[tokio::test]
    async fn scratch_sessions_start_through_the_hosts_mimux_which_names_them() {
        let base =
            ScratchSessionBase::try_new(SessionName::try_new("quake".to_owned()).unwrap()).unwrap();
        let work = ProjectPath::try_new("/srv/it's work".into()).unwrap();
        let (directory, ssh) = fake_ssh("echo 'quake-2'");
        assert_eq!(
            ssh.start_scratch_session(&host(), &base, None)
                .await
                .unwrap()
                .as_ref(),
            "quake-2"
        );
        assert_eq!(
            arguments(&directory).last().unwrap(),
            "'mimux' 'terminal' 'scratch' 'quake'"
        );
        let (directory, ssh) = fake_ssh("echo 'quake-2'");
        ssh.start_scratch_session(&host(), &base, Some(&work))
            .await
            .unwrap();
        assert_eq!(
            arguments(&directory).last().unwrap(),
            r"'mimux' 'terminal' 'scratch' 'quake' '--dir' '/srv/it'\''s work'"
        );
        for (body, message) in [
            ("exit 0", "without naming it"),
            ("echo 'bad name'", "without naming it"),
            (
                "echo 'mimux: the directory /srv/missing does not exist' >&2; exit 4",
                "the Mimux on notebook refused a quake session: the directory /srv/missing does \
                 not exist",
            ),
            (
                "echo 'Connection refused' >&2; exit 255",
                "cannot reach notebook",
            ),
        ] {
            let (_directory, ssh) = fake_ssh(body);
            let error = ssh
                .start_scratch_session(&host(), &base, Some(&work))
                .await
                .unwrap_err();
            assert!(format!("{error:#}").contains(message), "{body}: {error:#}");
        }
    }

    #[tokio::test]
    async fn a_host_whose_mimux_predates_the_directory_flag_refuses_rather_than_using_home() {
        let base =
            ScratchSessionBase::try_new(SessionName::try_new("quake".to_owned()).unwrap()).unwrap();
        let work = ProjectPath::try_new("/srv/work".into()).unwrap();
        let (_directory, ssh) =
            fake_ssh("echo \"error: unexpected argument '--dir' found\" >&2; exit 2");
        let error = ssh
            .start_scratch_session(&host(), &base, Some(&work))
            .await
            .unwrap_err();
        assert!(
            matches!(&error, RemoteScratchSessionError::Unsupported(message)
            if message.starts_with(
                "the Mimux on notebook predates starting sessions in a directory"
            )),
            "{error:#}"
        );
        let (_directory, ssh) = fake_ssh("echo 'mimux: invalid base' >&2; exit 2");
        assert!(matches!(
            ssh.start_scratch_session(&host(), &base, Some(&work))
                .await
                .unwrap_err(),
            RemoteScratchSessionError::Refused(_)
        ));
    }

    #[tokio::test]
    async fn deletion_runs_the_hosts_mimux_and_reports_a_missing_session() {
        let session = SessionName::try_new("alpha-2".to_owned()).unwrap();
        let (directory, ssh) = fake_ssh("");
        assert!(ssh.delete_session(&host(), &session).await.unwrap());
        assert_eq!(
            arguments(&directory).last().unwrap(),
            "'mimux' 'terminal' 'delete' 'alpha-2'"
        );
        let (_directory, ssh) = fake_ssh("echo 'terminal session not found' >&2; exit 6");
        assert!(!ssh.delete_session(&host(), &session).await.unwrap());
        let (_directory, ssh) = fake_ssh(
            "echo 'ssh: connect to host notebook port 22: Connection timed out' >&2; exit 255",
        );
        let error = ssh.delete_session(&host(), &session).await.unwrap_err();
        assert!(
            matches!(&error, RemoteHostCommandError::Unreachable(unreachable)
                if unreachable.failure == RemoteHostFailureKind::ConnectTimedOut),
            "{error:?}"
        );
        assert_eq!(
            error.to_string(),
            "cannot reach notebook: ssh: connect to host notebook port 22: Connection timed out"
        );
        let (_directory, ssh) = fake_ssh("echo 'mimux: deleting failed' >&2; exit 1");
        assert!(matches!(
            ssh.delete_session(&host(), &session).await.unwrap_err(),
            RemoteHostCommandError::Failed(_)
        ));
    }

    async fn upload(
        ssh: &Ssh,
        name: &str,
        bytes: Vec<u8>,
    ) -> Result<AbsoluteFilePath, RemoteProjectUploadError> {
        ssh.upload_project_file(
            &host(),
            &ProjectId::try_new("ALP".to_owned()).unwrap(),
            &UploadFileName::try_new(name.to_owned()).unwrap(),
            &UploadFileBytes::try_new(bytes).unwrap(),
        )
        .await
    }

    #[tokio::test]
    async fn uploads_send_the_file_to_the_hosts_mimux_and_return_the_path_it_reports() {
        let (directory, ssh) = fake_ssh(
            "cat > \"$(dirname \"$0\")/received\"\n\
             printf '{\\n  \"path\": \"/srv/alpha/.mimux/uploaded/-draft (1).md\",\\n  \
             \"size_bytes\": 300000\\n}\\n'",
        );
        let bytes = (0..300_000_u32)
            .map(|index| u8::try_from(index % 251).unwrap())
            .collect::<Vec<_>>();
        let path = upload(&ssh, "-draft.md", bytes.clone()).await.unwrap();
        assert_eq!(
            path.into_inner(),
            "/srv/alpha/.mimux/uploaded/-draft (1).md"
        );
        assert_eq!(
            std::fs::read(directory.path().join("received")).unwrap(),
            bytes
        );
        let arguments = arguments(&directory);
        assert_eq!(
            arguments[arguments.len() - 2..],
            [
                "notebook",
                "'mimux' 'project' 'upload' 'ALP' '-' '--name=-draft.md' '--json'"
            ]
        );
        assert!(arguments.contains(&"BatchMode=yes".to_owned()));
    }

    #[tokio::test]
    async fn forwarded_requests_reach_the_hosts_mimux_on_its_input_and_return_its_reply() {
        let (directory, ssh) = fake_ssh(
            "cat > \"$(dirname \"$0\")/received\"\n\
             printf 'encoded reply'",
        );
        let reply = ssh
            .forward_request(&host(), "read-file", b"encoded request")
            .await
            .unwrap();
        assert_eq!(reply, b"encoded reply");
        assert_eq!(
            std::fs::read(directory.path().join("received")).unwrap(),
            b"encoded request"
        );
        let arguments = arguments(&directory);
        assert_eq!(
            arguments[arguments.len() - 2..],
            ["notebook", "'mimux' 'forward' 'read-file'"]
        );
    }

    #[tokio::test]
    async fn forwarding_failures_say_whether_the_host_or_its_mimux_is_missing() {
        type Category = fn(&HostForwardError) -> bool;
        let cases: [(&str, Category, &str); 4] = [
            (
                "echo 'ssh: connect to host notebook port 22: Connection refused' >&2; exit 255",
                |error| {
                    matches!(error, HostForwardError::Unreachable(unreachable)
                        if unreachable.failure == RemoteHostFailureKind::ConnectionRefused)
                },
                "cannot reach notebook: ssh: connect to host notebook port 22: Connection refused",
            ),
            (
                "echo 'mimux: Mimux server is not running on port 7681' >&2; exit 5",
                |error| matches!(error, HostForwardError::Unavailable(_)),
                "the Mimux on notebook is unavailable: Mimux server is not running on port 7681",
            ),
            (
                "echo \"error: unrecognized subcommand 'forward'\" >&2; exit 2",
                |error| matches!(error, HostForwardError::Unsupported(_)),
                "the Mimux on notebook predates forwarded requests; update it there: \
                 error: unrecognized subcommand 'forward'",
            ),
            (
                "echo 'mimux: not found' >&2; exit 127",
                |error| matches!(error, HostForwardError::Unsupported(_)),
                "notebook has no mimux on its non-interactive PATH: mimux: not found",
            ),
        ];
        for (body, category, message) in cases {
            let (_directory, ssh) = fake_ssh(&format!("cat > /dev/null\n{body}"));
            let error = ssh
                .forward_request(&host(), "read-file", b"request")
                .await
                .unwrap_err();
            assert!(category(&error), "{body}: {error:?}");
            assert_eq!(error.to_string(), message, "{body}");
        }
    }

    #[tokio::test]
    async fn upload_failures_keep_the_hosts_explanation_and_category() {
        type Category = fn(&RemoteProjectUploadError) -> bool;
        let cases: [(&str, Category, &str); 10] = [
            (
                "echo 'ssh: Could not resolve hostname notebook: Name or service not known' >&2; \
                 exit 255",
                |error| {
                    matches!(error, RemoteProjectUploadError::Unreachable(unreachable)
                        if unreachable.failure == RemoteHostFailureKind::ResolveFailed)
                },
                "cannot reach notebook: ssh: Could not resolve hostname notebook: Name or service \
                 not known",
            ),
            (
                "echo 'mimux: Mimux server is not running on port 7681' >&2; exit 5",
                |error| matches!(error, RemoteProjectUploadError::Unavailable(_)),
                "the Mimux on notebook is unavailable: Mimux server is not running on port 7681",
            ),
            (
                "echo 'mimux: project was not found' >&2; exit 6",
                |error| matches!(error, RemoteProjectUploadError::NotFound(_)),
                "the Mimux on notebook refused the upload: project was not found",
            ),
            (
                "echo 'mimux: project is paused' >&2; exit 4",
                |error| matches!(error, RemoteProjectUploadError::Refused(_)),
                "the Mimux on notebook refused the upload: project is paused",
            ),
            (
                "echo 'mimux: upload destination is not a directory' >&2; exit 2",
                |error| matches!(error, RemoteProjectUploadError::Refused(_)),
                "the Mimux on notebook refused the upload: upload destination is not a directory",
            ),
            (
                "printf 'error: the following required arguments were not provided:\\n  \
                 --to <TO>\\n' >&2; exit 2",
                |error| matches!(error, RemoteProjectUploadError::Unsupported(_)),
                "the Mimux on notebook predates uploads from standard input; update it there: \
                 error: the following required arguments were not provided:",
            ),
            (
                "echo 'sh: 1: mimux: not found' >&2; exit 127",
                |error| matches!(error, RemoteProjectUploadError::Unsupported(_)),
                "notebook has no mimux on its non-interactive PATH: sh: 1: mimux: not found",
            ),
            (
                "echo 'mimux: project upload failed' >&2; exit 1",
                |error| matches!(error, RemoteProjectUploadError::Failed(_)),
                "uploading to notebook failed: mimux: project upload failed",
            ),
            (
                "cat > /dev/null; echo 'Uploaded: /srv/alpha/notes.txt'",
                |error| matches!(error, RemoteProjectUploadError::Failed(_)),
                "the Mimux on notebook stored the file without naming it",
            ),
            (
                "cat > /dev/null; echo '{\"path\": \"notes.txt\"}'",
                |error| matches!(error, RemoteProjectUploadError::Failed(_)),
                "the Mimux on notebook stored the file without naming it",
            ),
        ];
        for (body, category, message) in cases {
            let (_directory, ssh) = fake_ssh(body);
            // Larger than a pipe's buffer, so hosts that never read it still fail as they explain.
            let error = upload(&ssh, "notes.txt", vec![b'x'; 1 << 20])
                .await
                .unwrap_err();
            assert!(category(&error), "{body}: {error:?}");
            assert_eq!(error.to_string(), message, "{body}");
        }
    }
}
