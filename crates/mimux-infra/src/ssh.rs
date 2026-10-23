//! Tmux and Mimux on other hosts through the `ssh` executable and the user's SSH configuration.
//!
//! `ssh` joins the remote command's words with spaces for the remote login shell, so each word
//! is quoted here. Unquoted, `#{session_name}` starts a comment and zsh expands `=name` to a
//! command path.

use std::{io::Read, path::PathBuf, process::Stdio, time::Duration};

use anyhow::Context as _;
use mimux_application::ports::{
    RemoteHostClient, TerminalClientError, TerminalIo, TerminalSession,
};
use mimux_models::{
    ProjectId, RemoteHost, ScratchSessionBase, SessionName,
    terminal::{TerminalVisibility, dimensions::TerminalDimensions},
};

use crate::{
    multiplexer::driver::MultiplexerDriver as _,
    pty::{ChildSpec, PtyProcess},
    tmux::Tmux,
};

/// Bounds connection setup, so an unreachable host fails fast instead of waiting for TCP.
const CONNECT_TIMEOUT_SECONDS_LIST: u32 = 5;
const CONNECT_TIMEOUT_SECONDS_ATTACH: u32 = 10;
/// Bounds a whole listing, including authentication and the remote command.
const LIST_DURATION_MAX: Duration = Duration::from_secs(10);
/// Bounds a whole command of the host's Mimux, which also waits for its server.
const MIMUX_COMMAND_DURATION_MAX: Duration = Duration::from_secs(20);
/// Detects a vanished host within about 45 seconds instead of TCP's much longer timeout. A
/// connection shared through `ControlMaster` uses the options of the client that started it.
/// Gives an attachment its own connection. When a client sharing a connection is killed abruptly,
/// the shared connection survives it and Tailscale SSH keeps the remote tmux client attached.
const UNSHARED_CONNECTION_OPTIONS: [&str; 2] = ["-o", "ControlPath=none"];
const SERVER_ALIVE_OPTIONS: [&str; 4] = [
    "-o",
    "ServerAliveInterval=15",
    "-o",
    "ServerAliveCountMax=3",
];
/// The exit status `ssh` reserves for its own failures, such as a lost connection.
pub const SSH_FAILURE_EXIT_CODE: i32 = 255;
/// Bounds how long a closed attachment waits for `ssh` to report why it exited.
#[cfg(target_os = "linux")]
const SSH_EXIT_WAIT_MAX: Duration = Duration::from_secs(1);
#[cfg(target_os = "linux")]
const SSH_EXIT_POLL_INTERVAL: Duration = Duration::from_millis(10);
/// The exit status Mimux commands report for a missing session.
const MIMUX_NOT_FOUND_EXIT_CODE: i32 = 6;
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

    /// Runs a command of the host's Mimux without prompting for credentials.
    async fn run_mimux(
        &self,
        host: &RemoteHost,
        arguments: &[&str],
    ) -> anyhow::Result<std::process::Output> {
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
        tokio::time::timeout(MIMUX_COMMAND_DURATION_MAX, command.output())
            .await
            .with_context(|| {
                format!("{host} did not answer within {MIMUX_COMMAND_DURATION_MAX:?}")
            })?
            .with_context(|| format!("running {} for {host}", self.executable))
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
    /// sharing the window at the smallest client's size. A hidden viewer cannot later stop sizing
    /// the window, because this machine cannot name the remote client, so every attachment sizes
    /// it.
    fn attach_terminal_spec(&self, host: &RemoteHost, session: &SessionName) -> ChildSpec {
        let tmux_arguments = Tmux::attach_args(session, TerminalVisibility::Shown);
        let remote_words = std::iter::once("tmux")
            .chain(tmux_arguments.iter().map(String::as_str))
            .collect::<Vec<_>>();
        ChildSpec {
            program: self.executable.to_owned(),
            args: attach_arguments(host, &remote_words),
        }
    }
}

/// Requests a terminal on its own connection, which a vanished host drops within about a minute.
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

    fn open(
        &self,
        host: &RemoteHost,
        session: &SessionName,
        dimensions: TerminalDimensions,
    ) -> Result<Box<dyn TerminalSession>, TerminalClientError> {
        let spec = self.ssh.attach_terminal_spec(host, session);
        let process =
            PtyProcess::spawn(&spec, &self.home, dimensions).map_err(TerminalClientError::Open)?;
        Ok(Box::new(RemoteTerminalSession { process }))
    }
}

/// An attachment whose working directory and other clients live on another host.
struct RemoteTerminalSession {
    process: PtyProcess,
}

impl TerminalSession for RemoteTerminalSession {
    fn take_io(&mut self) -> Option<TerminalIo> {
        let ssh = self.process.child_pid();
        let (reader, input) = self.process.take_io()?.into_parts();
        Some(TerminalIo::new(
            Box::new(AttachmentOutput { reader, ssh }),
            input,
        ))
    }

    fn resize(&self, dimensions: TerminalDimensions) -> anyhow::Result<()> {
        self.process.resize(dimensions)
    }

    fn shutdown(self: Box<Self>) {
        self.process.shutdown();
    }
}

/// An attachment's output, which ends in an error instead of end of file when `ssh` lost its
/// connection, so the stream closes without announcing that the session ended and its client
/// reattaches. Detaching or the session ending still ends the output.
struct AttachmentOutput {
    reader: Box<dyn Read + Send>,
    ssh: Option<u32>,
}

impl Read for AttachmentOutput {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let read = self.reader.read(buffer)?;
        if read == 0 && self.ssh.is_some_and(lost_connection) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::ConnectionAborted,
                "ssh lost the connection to the host",
            ));
        }
        Ok(read)
    }
}

/// Waits briefly for `ssh` to exit after its terminal closed and reports whether it exited with
/// its own failure status. The child stays unreaped, so its owner still collects it.
#[cfg(target_os = "linux")]
fn lost_connection(pid: libc::id_t) -> bool {
    let deadline = std::time::Instant::now() + SSH_EXIT_WAIT_MAX;
    loop {
        // SAFETY: an all-zero `siginfo_t` is a valid value for `waitid` to overwrite.
        let mut information: libc::siginfo_t = unsafe { std::mem::zeroed() };
        // SAFETY: `information` is a valid, writable `siginfo_t`; `WNOWAIT` leaves the child
        // waitable by its owner.
        let result = unsafe {
            libc::waitid(
                libc::P_PID,
                pid,
                &raw mut information,
                libc::WEXITED | libc::WNOWAIT | libc::WNOHANG,
            )
        };
        if result != 0 {
            return false;
        }
        // SAFETY: `waitid` succeeded, so the pid field is initialized; zero means still running.
        if unsafe { information.si_pid() } != 0 {
            // SAFETY: a reported child carries its exit status.
            let status = unsafe { information.si_status() };
            return information.si_code == libc::CLD_EXITED && status == SSH_FAILURE_EXIT_CODE;
        }
        if std::time::Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(SSH_EXIT_POLL_INTERVAL);
    }
}

#[cfg(not(target_os = "linux"))]
fn lost_connection(_pid: u32) -> bool {
    false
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
                "ServerAliveInterval=15",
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
            )
            .unwrap();
        let (mut reader, _input) = session.take_io().unwrap().into_parts();
        let mut output = Vec::new();
        let ended = reader.read_to_end(&mut output).map(|_| ());
        session.shutdown();
        ended.map(|()| String::from_utf8_lossy(&output).into_owned())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_lost_connection_fails_the_attachment_output_instead_of_ending_it() {
        let (_directory, ssh) = fake_ssh("printf 'attached\\n'; exit 255");
        let error = attachment_end(ssh).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::ConnectionAborted);
    }

    #[test]
    fn detaching_or_a_failed_attach_ends_the_attachment_output() {
        for status in [0, 1] {
            let (_directory, ssh) = fake_ssh(&format!("printf 'attached\\n'; exit {status}"));
            assert!(
                attachment_end(ssh).unwrap().contains("attached"),
                "{status}"
            );
        }
    }

    #[test]
    fn server_attachments_share_the_window_at_the_smallest_size() {
        let spec = Ssh::default().attach_terminal_spec(
            &host(),
            &SessionName::try_new("alpha-2".to_owned()).unwrap(),
        );
        assert_eq!(spec.program, "ssh");
        assert_eq!(spec.args[..3], ["-t", "-o", "ControlPath=none"]);
        assert_eq!(
            spec.args.last().unwrap(),
            "'tmux' '-N' '-T' 'sync' 'set-option' '-w' '-t' '=alpha-2:' 'window-size' 'smallest' \
             ';' 'attach-session' '-t' '=alpha-2'"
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
                "ServerAliveInterval=15",
                "-o",
                "ServerAliveCountMax=3",
                "--",
                "notebook",
                "'tmux' 'attach-session' '-t' '=alpha-2'",
            ]
        );
    }
}
