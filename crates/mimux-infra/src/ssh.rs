//! Tmux and Mimux on other hosts through the `ssh` executable and the user's SSH configuration.
//!
//! `ssh` joins the remote command's words with spaces for the remote login shell, so each word
//! is quoted here. Unquoted, `#{session_name}` starts a comment and zsh expands `=name` to a
//! command path.

use std::{path::PathBuf, process::Stdio, time::Duration};

use anyhow::Context as _;
use mimux_application::ports::{
    RemoteHostClient, RemoteProjectUploadError, TerminalClientError, TerminalSession,
    terminal_activity_client::TerminalPaneInspection,
};
use mimux_models::{
    ProjectId, RemoteHost, ScratchSessionBase, SessionName, UploadFileBytes, UploadFileName,
    files::AbsoluteFilePath,
    terminal::{TerminalVisibility, dimensions::TerminalDimensions},
};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

use crate::{multiplexer::driver::MultiplexerDriver as _, pty::ChildSpec, tmux::Tmux};

mod activity_watch;
mod agents;
mod attachment;
mod client_visibility;
mod frames;
mod tmux_activity;

pub use activity_watch::SshActivityWatch;
pub use agents::{AgentWatchSync, SshAgentsObserver};
pub use tmux_activity::SshTmuxActivity;

/// Bounds connection setup, so an unreachable host fails fast instead of waiting for TCP.
const CONNECT_TIMEOUT_SECONDS_LIST: u32 = 5;
const CONNECT_TIMEOUT_SECONDS_ATTACH: u64 = 10;
/// Bounds a whole listing, including authentication and the remote command.
const LIST_DURATION_MAX: Duration = Duration::from_secs(10);
/// Bounds a whole command of the host's Mimux, which also waits for its server.
const MIMUX_COMMAND_DURATION_MAX: Duration = Duration::from_secs(20);
/// Bounds a whole upload, including sending the file, below the five minutes clients allow it.
const MIMUX_UPLOAD_DURATION_MAX: Duration = Duration::from_secs(240);
/// Bounds a whole forwarded request, whose reply can carry a file as large as an upload.
const MIMUX_FORWARD_DURATION_MAX: Duration = MIMUX_UPLOAD_DURATION_MAX;
/// Bounds a forwarded reply above the largest file the host's Mimux reads and its highlighting.
const MIMUX_FORWARD_REPLY_BYTES_MAX: u64 = 128 * 1024 * 1024;
/// Gives an attachment its own connection. When a client sharing a connection is killed abruptly,
/// the shared connection survives it and Tailscale SSH keeps the remote tmux client attached.
const UNSHARED_CONNECTION_OPTIONS: [&str; 2] = ["-o", "ControlPath=none"];
/// Detects a vanished host within about 90 seconds instead of TCP's much longer timeout, while an
/// idle connection on a metered link sends a probe only every 30 seconds. A connection shared
/// through `ControlMaster` uses the options of the client that started it.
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

    /// Lists the sessions of the host's default tmux server without prompting for credentials.
    /// A host without a running tmux server has no sessions; names that cannot be Mimux sessions
    /// are skipped.
    pub async fn list_tmux_sessions(&self, host: &RemoteHost) -> anyhow::Result<Vec<SessionName>> {
        let mut command = tokio::process::Command::new(self.executable);
        command
            .args(["-T", "-o", "BatchMode=yes", "-o"])
            .arg(format!("ConnectTimeout={CONNECT_TIMEOUT_SECONDS_LIST}"))
            .args(SERVER_ALIVE_OPTIONS)
            .arg("--")
            .arg(host.as_ref())
            .arg(remote_command(&[
                "tmux",
                "list-sessions",
                "-F",
                "#{session_name}",
            ]))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let output = tokio::time::timeout(LIST_DURATION_MAX, command.output())
            .await
            .with_context(|| format!("{host} did not answer within {LIST_DURATION_MAX:?}"))?
            .with_context(|| format!("running {} for {host}", self.executable))?;
        let stderr = shown_stderr(&output.stderr);
        if output.status.success() {
            let stdout = String::from_utf8(output.stdout)
                .context("tmux returned non-UTF-8 session names")?;
            return Ok(stdout
                .lines()
                .filter_map(|line| SessionName::try_new(line.to_owned()).ok())
                .collect());
        }
        match output.status.code() {
            Some(1) if means_no_tmux_server(&stderr) => Ok(Vec::new()),
            Some(SSH_FAILURE_EXIT_CODE) => anyhow::bail!("cannot reach {host}: {stderr}"),
            _ => anyhow::bail!(
                "listing tmux sessions on {host} failed with {}: {stderr}",
                output.status
            ),
        }
    }

    /// Creates a project's session through the host's own Mimux, which knows where the project
    /// lives there and how its sessions start, without prompting for credentials.
    pub async fn create_project_session(
        &self,
        host: &RemoteHost,
        project: &ProjectId,
        session: &SessionName,
    ) -> anyhow::Result<()> {
        let output = self
            .run_mimux(
                host,
                &["project", "sessions", project.as_ref(), session.as_ref()],
            )
            .await?;
        if output.status.success() {
            return Ok(());
        }
        let stderr = shown_stderr(&output.stderr);
        match output.status.code() {
            Some(SSH_FAILURE_EXIT_CODE) => anyhow::bail!("cannot reach {host}: {stderr}"),
            _ => anyhow::bail!("creating {session} on {host} failed: {stderr}"),
        }
    }

    /// Starts a session outside every project through the host's own Mimux, which places it in
    /// the home directory there and prints the name it took, without prompting for credentials.
    pub async fn start_scratch_session(
        &self,
        host: &RemoteHost,
        base: &ScratchSessionBase,
    ) -> anyhow::Result<SessionName> {
        let output = self
            .run_mimux(
                host,
                &["terminal", "scratch", base.as_session_name().as_ref()],
            )
            .await?;
        let stderr = shown_stderr(&output.stderr);
        if !output.status.success() {
            match output.status.code() {
                Some(SSH_FAILURE_EXIT_CODE) => anyhow::bail!("cannot reach {host}: {stderr}"),
                _ => anyhow::bail!("starting a {base} session on {host} failed: {stderr}"),
            }
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        let name = stdout.lines().last().unwrap_or_default().trim();
        SessionName::try_new(name.to_owned()).with_context(|| {
            format!("the Mimux on {host} started a {base} session without naming it: {stdout:?}")
        })
    }

    /// Ends a session through the host's own Mimux, which also closes its saved tabs there;
    /// false when the host has neither the session nor a tab for it.
    pub async fn delete_session(
        &self,
        host: &RemoteHost,
        session: &SessionName,
    ) -> anyhow::Result<bool> {
        let output = self
            .run_mimux(host, &["terminal", "delete", session.as_ref()])
            .await?;
        if output.status.success() {
            return Ok(true);
        }
        let stderr = shown_stderr(&output.stderr);
        match output.status.code() {
            Some(MIMUX_NOT_FOUND_EXIT_CODE) => Ok(false),
            Some(SSH_FAILURE_EXIT_CODE) => anyhow::bail!("cannot reach {host}: {stderr}"),
            _ => anyhow::bail!("deleting {session} on {host} failed: {stderr}"),
        }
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

    /// Attaches the calling terminal to a session on the host's default tmux server.
    #[must_use]
    pub fn attach_tmux_session(
        &self,
        host: &RemoteHost,
        session: &SessionName,
    ) -> std::process::Command {
        let mut command = std::process::Command::new(self.executable);
        command.args(attach_arguments(
            host,
            &["tmux", "attach-session", "-t", &format!("={session}")],
        ));
        command
    }

    /// Attaches a server terminal to the host's session as this machine's terminals attach theirs,
    /// sharing the window at the smallest client's size, unless `visibility` attaches it hidden.
    /// The readiness marker names the terminal the host's tmux client attaches on, which later
    /// visibility changes flag there.
    fn attach_terminal_spec(
        &self,
        host: &RemoteHost,
        session: &SessionName,
        visibility: TerminalVisibility,
    ) -> ChildSpec {
        let tmux_arguments = Tmux::attach_args(session, visibility);
        let remote_words = std::iter::once("tmux")
            .chain(tmux_arguments.iter().map(String::as_str))
            .collect::<Vec<_>>();
        let mut args = attach_arguments(host, &remote_words);
        if let Some(command) = args.last_mut() {
            *command = format!("printf '\\036mimux-ssh-ready %s\\037' \"$(tty)\"; exec {command}");
        }
        ChildSpec {
            program: self.executable.to_owned(),
            args,
        }
    }
}

/// Requests a terminal on its own connection, which a vanished host drops within about 90 seconds.
fn attach_arguments(host: &RemoteHost, remote_words: &[&str]) -> Vec<String> {
    let mut arguments = vec!["-t".to_owned()];
    arguments.extend(UNSHARED_CONNECTION_OPTIONS.map(str::to_owned));
    arguments.push("-o".to_owned());
    arguments.push(format!("ConnectTimeout={CONNECT_TIMEOUT_SECONDS_ATTACH}"));
    arguments.extend(SERVER_ALIVE_OPTIONS.map(str::to_owned));
    arguments.push("--".to_owned());
    arguments.push(host.as_ref().to_owned());
    arguments.push(remote_command(remote_words));
    arguments
}

/// Other hosts' tmux sessions and Mimux, reached through `ssh` from the server.
#[derive(Clone, Debug)]
pub struct SshRemoteHosts {
    ssh: Ssh,
    home: PathBuf,
}

/// Starts attachments in the user's home directory.
impl Default for SshRemoteHosts {
    fn default() -> Self {
        Self::new(dirs::home_dir().unwrap_or_else(|| PathBuf::from("/")))
    }
}

impl SshRemoteHosts {
    /// Starts attachments in `home`, as this machine's terminals start.
    #[must_use]
    pub fn new(home: PathBuf) -> Self {
        Self {
            ssh: Ssh::default(),
            home,
        }
    }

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

    /// Lists every pane of `host`'s tmux; see [`Ssh::scan_tmux_panes`].
    ///
    /// # Errors
    ///
    /// Explains for the user why the host or its tmux did not answer.
    pub async fn scan_panes(
        &self,
        host: &RemoteHost,
    ) -> anyhow::Result<Vec<TerminalPaneInspection>> {
        self.ssh.scan_tmux_panes(host).await
    }

    /// Inspects and observes `host`'s tmux sessions for activity.
    #[must_use]
    pub fn tmux_activity(&self, host: RemoteHost) -> SshTmuxActivity {
        SshTmuxActivity::new(self.ssh, host)
    }
}

impl RemoteHostClient for SshRemoteHosts {
    async fn list_sessions(&self, host: &RemoteHost) -> anyhow::Result<Vec<SessionName>> {
        self.ssh.list_tmux_sessions(host).await
    }

    async fn create_project_session(
        &self,
        host: &RemoteHost,
        project: &ProjectId,
        session: &SessionName,
    ) -> anyhow::Result<()> {
        self.ssh
            .create_project_session(host, project, session)
            .await
    }

    async fn start_scratch_session(
        &self,
        host: &RemoteHost,
        base: &ScratchSessionBase,
    ) -> anyhow::Result<SessionName> {
        self.ssh.start_scratch_session(host, base).await
    }

    async fn delete_session(
        &self,
        host: &RemoteHost,
        session: &SessionName,
    ) -> anyhow::Result<bool> {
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

    fn open(
        &self,
        host: &RemoteHost,
        session: &SessionName,
        dimensions: TerminalDimensions,
        visibility: TerminalVisibility,
    ) -> Result<Box<dyn TerminalSession>, TerminalClientError> {
        let spec = self.ssh.attach_terminal_spec(host, session, visibility);
        attachment::open(&spec, &self.home, dimensions, self.ssh, host)
            .map_err(TerminalClientError::Open)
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
    match code {
        Some(SSH_FAILURE_EXIT_CODE) => {
            RemoteProjectUploadError::Unavailable(format!("cannot reach {host}: {stderr}"))
        }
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

/// Why another host's Mimux did not answer a forwarded request. Each message explains it for the
/// user.
#[derive(Debug, thiserror::Error)]
pub enum HostForwardError {
    /// Neither the host nor its Mimux server answered.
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
    match code {
        Some(SSH_FAILURE_EXIT_CODE) => {
            HostForwardError::Unavailable(format!("cannot reach {host}: {stderr}"))
        }
        Some(MIMUX_UNAVAILABLE_EXIT_CODE) => HostForwardError::Unavailable(format!(
            "the Mimux on {host} is unavailable: {}",
            stderr.strip_prefix(MIMUX_ERROR_PREFIX).unwrap_or(stderr)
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

/// Single-quotes each word for the remote login shell.
fn remote_command(words: &[&str]) -> String {
    words
        .iter()
        .map(|word| format!("'{}'", word.replace('\'', r"'\''")))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Tmux reports a missing default server as `no server running on …` or, when its socket file
/// is absent, `error connecting to …`.
fn means_no_tmux_server(stderr: &str) -> bool {
    stderr.starts_with("no server running on ") || stderr.starts_with("error connecting to ")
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
    use std::io::Read as _;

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
        let (directory, ssh) = fake_ssh("printf 'alpha\\nalpha-2\\nbad.name\\n'");
        let sessions = ssh.list_tmux_sessions(&host()).await.unwrap();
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
                "'tmux' 'list-sessions' '-F' '#{session_name}'",
            ]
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
    async fn a_host_without_a_tmux_server_has_no_sessions() {
        for message in [
            "no server running on /tmp/tmux-1000/default",
            "error connecting to /tmp/tmux-1000/default (No such file or directory)",
        ] {
            let (_directory, ssh) = fake_ssh(&format!("echo '{message}' >&2; exit 1"));
            assert_eq!(ssh.list_tmux_sessions(&host()).await.unwrap(), []);
        }
    }

    #[tokio::test]
    async fn connection_and_remote_failures_report_their_cause() {
        let (_directory, ssh) = fake_ssh(
            "echo 'ssh: connect to host notebook port 22: No route to host' >&2; exit 255",
        );
        let error = ssh.list_tmux_sessions(&host()).await.unwrap_err();
        assert_eq!(
            error.to_string(),
            "cannot reach notebook: ssh: connect to host notebook port 22: No route to host"
        );
        let (_directory, ssh) = fake_ssh("echo 'sh: 1: tmux: not found' >&2; exit 127");
        let error = ssh.list_tmux_sessions(&host()).await.unwrap_err();
        assert!(error.to_string().contains("tmux: not found"), "{error}");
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
    async fn scratch_sessions_start_through_the_hosts_mimux_which_names_them() {
        let base =
            ScratchSessionBase::try_new(SessionName::try_new("quake".to_owned()).unwrap()).unwrap();
        let (directory, ssh) = fake_ssh("echo 'quake-2'");
        assert_eq!(
            ssh.start_scratch_session(&host(), &base)
                .await
                .unwrap()
                .as_ref(),
            "quake-2"
        );
        assert_eq!(
            arguments(&directory).last().unwrap(),
            "'mimux' 'terminal' 'scratch' 'quake'"
        );
        for (body, message) in [
            ("exit 0", "without naming it"),
            ("echo 'bad name'", "without naming it"),
            (
                "echo 'unrecognized subcommand' >&2; exit 2",
                "starting a quake session on notebook failed: unrecognized subcommand",
            ),
            (
                "echo 'Connection refused' >&2; exit 255",
                "cannot reach notebook",
            ),
        ] {
            let (_directory, ssh) = fake_ssh(body);
            let error = ssh.start_scratch_session(&host(), &base).await.unwrap_err();
            assert!(format!("{error:#}").contains(message), "{body}: {error:#}");
        }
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
        let (_directory, ssh) = fake_ssh("echo 'Connection refused' >&2; exit 255");
        assert_eq!(
            ssh.delete_session(&host(), &session)
                .await
                .unwrap_err()
                .to_string(),
            "cannot reach notebook: Connection refused"
        );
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
                "echo 'Connection refused' >&2; exit 255",
                |error| matches!(error, HostForwardError::Unavailable(_)),
                "cannot reach notebook: Connection refused",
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
                "echo 'Connection refused' >&2; exit 255",
                |error| matches!(error, RemoteProjectUploadError::Unavailable(_)),
                "cannot reach notebook: Connection refused",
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

    /// Reads an attachment's output until it ends and returns how it ended.
    fn attachment_end(ssh: Ssh) -> std::io::Result<String> {
        let hosts = SshRemoteHosts {
            ssh,
            home: std::env::temp_dir(),
        };
        let mut session = hosts
            .open(
                &host(),
                &SessionName::try_new("alpha".to_owned()).unwrap(),
                TerminalDimensions::default(),
                TerminalVisibility::Shown,
            )
            .unwrap();
        let (mut reader, _input) = session.take_io().unwrap().into_parts();
        let mut output = Vec::new();
        let ended = reader.read_to_end(&mut output).map(|_| ());
        session.shutdown();
        ended.map(|()| String::from_utf8_lossy(&output).into_owned())
    }

    #[test]
    fn connecting_preserves_terminal_bytes_after_the_readiness_marker() {
        let (_directory, ssh) =
            fake_ssh("printf 'SSH banner\\n\\037\\036mimux-ssh-ready\\037attached\\n'; exit 0");
        assert_eq!(attachment_end(ssh).unwrap(), "attached\r\n");
    }

    #[test]
    fn a_connection_failure_is_refused_before_opening_the_terminal() {
        let (_directory, ssh) = fake_ssh("printf 'host unreachable' >&2; exit 255");
        let hosts = SshRemoteHosts {
            ssh,
            home: std::env::temp_dir(),
        };
        let error = hosts
            .open(
                &host(),
                &SessionName::try_new("alpha".to_owned()).unwrap(),
                TerminalDimensions::default(),
                TerminalVisibility::Shown,
            )
            .err()
            .unwrap();
        let error = anyhow::Error::new(error);
        assert!(
            format!("{error:#}").contains("host unreachable"),
            "{error:#}"
        );
    }

    #[test]
    fn a_connection_without_the_remote_readiness_marker_times_out() {
        let (_directory, ssh) = fake_ssh("exec sleep 30");
        let hosts = SshRemoteHosts {
            ssh,
            home: std::env::temp_dir(),
        };
        let started = std::time::Instant::now();
        let error = hosts
            .open(
                &host(),
                &SessionName::try_new("alpha".to_owned()).unwrap(),
                TerminalDimensions::default(),
                TerminalVisibility::Shown,
            )
            .err()
            .unwrap();
        let error = anyhow::Error::new(error);
        assert!(
            format!("{error:#}").contains("did not become ready"),
            "{error:#}"
        );
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "{:?}",
            started.elapsed()
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_lost_connection_fails_the_attachment_output_instead_of_ending_it() {
        let (_directory, ssh) = fake_ssh("printf '\\036mimux-ssh-ready\\037attached\\n'; exit 255");
        let error = attachment_end(ssh).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::ConnectionAborted);
    }

    #[test]
    fn detaching_or_a_failed_attach_ends_the_attachment_output() {
        for status in [0, 1] {
            let (_directory, ssh) = fake_ssh(&format!(
                "printf '\\036mimux-ssh-ready\\037attached\\n'; exit {status}"
            ));
            assert!(
                attachment_end(ssh).unwrap().contains("attached"),
                "{status}"
            );
        }
    }

    #[test]
    fn server_attachments_share_the_window_at_the_smallest_size_and_name_their_terminal() {
        let spec = Ssh::default().attach_terminal_spec(
            &host(),
            &SessionName::try_new("alpha-2".to_owned()).unwrap(),
            TerminalVisibility::Shown,
        );
        assert_eq!(spec.program, "ssh");
        assert_eq!(spec.args[..3], ["-t", "-o", "ControlPath=none"]);
        assert_eq!(
            spec.args.last().unwrap(),
            "printf '\\036mimux-ssh-ready %s\\037' \"$(tty)\"; exec 'tmux' '-N' '-T' 'sync' 'set-option' '-w' '-t' '=alpha-2:' 'window-size' 'smallest' \
             ';' 'attach-session' '-t' '=alpha-2'"
        );
    }

    #[test]
    fn a_hidden_attachment_starts_without_sizing_the_window() {
        let spec = Ssh::default().attach_terminal_spec(
            &host(),
            &SessionName::try_new("alpha-2".to_owned()).unwrap(),
            TerminalVisibility::Hidden,
        );
        assert!(
            spec.args
                .last()
                .unwrap()
                .ends_with("'attach-session' '-f' 'ignore-size' '-t' '=alpha-2'"),
            "{spec:?}"
        );
    }

    /// Opens `alpha` through a stand-in `ssh` whose attachments print `marker` and stay attached,
    /// and which records every other command's arguments, one command per line, in `commands`.
    fn attachment_naming(marker: &str) -> (tempfile::TempDir, Box<dyn TerminalSession>) {
        let (directory, executable) = fixture_executable(
            "ssh",
            &format!(
                r#"for argument in "$@"; do remote="$argument"; done
case "$remote" in
  *"'attach-session'"*) printf '{marker}attached\n'; exec sleep 30 ;;
  *) printf '%s\n' "$*" >> "$(dirname "$0")/commands" ;;
esac"#
            ),
        );
        let hosts = SshRemoteHosts {
            ssh: Ssh::at(executable),
            home: std::env::temp_dir(),
        };
        let session = hosts
            .open(
                &host(),
                &SessionName::try_new("alpha".to_owned()).unwrap(),
                TerminalDimensions::default(),
                TerminalVisibility::Shown,
            )
            .unwrap();
        (directory, session)
    }

    #[test]
    fn hiding_and_showing_flag_the_named_client_over_a_shared_connection() {
        let (directory, session) = attachment_naming("\\036mimux-ssh-ready /dev/pts/7\\037");
        let control = session.visibility_control();
        control.set_visibility(TerminalVisibility::Hidden).unwrap();
        control.set_visibility(TerminalVisibility::Shown).unwrap();
        session.shutdown();
        let shared = "-T -o BatchMode=yes -o ConnectTimeout=5 -o ServerAliveInterval=30 \
                      -o ServerAliveCountMax=3 -- notebook";
        assert_eq!(
            std::fs::read_to_string(directory.path().join("commands"))
                .unwrap()
                .lines()
                .collect::<Vec<_>>(),
            [
                format!("{shared} 'tmux' 'refresh-client' '-t' '/dev/pts/7' '-f' 'ignore-size'"),
                format!("{shared} 'tmux' 'refresh-client' '-t' '/dev/pts/7' '-f' '!ignore-size'"),
            ]
        );
    }

    #[test]
    fn a_client_the_host_did_not_name_cannot_be_flagged() {
        for marker in [
            "\\036mimux-ssh-ready\\037",
            "\\036mimux-ssh-ready not a tty\\037",
        ] {
            let (directory, session) = attachment_naming(marker);
            let error = session
                .visibility_control()
                .set_visibility(TerminalVisibility::Hidden)
                .unwrap_err();
            session.shutdown();
            assert!(
                error.to_string().contains("did not name"),
                "{marker}: {error:#}"
            );
            assert!(!directory.path().join("commands").exists(), "{marker}");
        }
    }

    #[test]
    fn a_failed_flag_reports_the_hosts_explanation() {
        let (directory, executable) = fixture_executable(
            "ssh",
            r#"for argument in "$@"; do remote="$argument"; done
case "$remote" in
  *"'attach-session'"*) printf '\036mimux-ssh-ready /dev/pts/7\037'; exec sleep 30 ;;
  *) printf "can't find client: /dev/pts/7" >&2; exit 1 ;;
esac"#,
        );
        let hosts = SshRemoteHosts {
            ssh: Ssh::at(executable),
            home: directory.path().to_owned(),
        };
        let session = hosts
            .open(
                &host(),
                &SessionName::try_new("alpha".to_owned()).unwrap(),
                TerminalDimensions::default(),
                TerminalVisibility::Shown,
            )
            .unwrap();
        let error = session
            .visibility_control()
            .set_visibility(TerminalVisibility::Hidden)
            .unwrap_err();
        session.shutdown();
        assert!(
            format!("{error:#}").contains("can't find client: /dev/pts/7"),
            "{error:#}"
        );
    }

    #[test]
    fn attaching_requests_a_terminal_and_targets_the_exact_session() {
        let command = Ssh::default().attach_tmux_session(
            &host(),
            &SessionName::try_new("alpha-2".to_owned()).unwrap(),
        );
        assert_eq!(command.get_program(), "ssh");
        assert_eq!(
            command
                .get_args()
                .map(|argument| argument.to_str().unwrap())
                .collect::<Vec<_>>(),
            [
                "-t",
                "-o",
                "ControlPath=none",
                "-o",
                "ConnectTimeout=10",
                "-o",
                "ServerAliveInterval=30",
                "-o",
                "ServerAliveCountMax=3",
                "--",
                "notebook",
                "'tmux' 'attach-session' '-t' '=alpha-2'",
            ]
        );
    }
}
