//! Tmux terminal multiplexer adapters.

use std::{
    path::PathBuf,
    process::{Command, Output},
    sync::Arc,
};

use mimux_application::ports::{
    MuxClient, MuxClientError, TerminalClient, TerminalClientError, TerminalSession,
    TerminalTarget, TerminalWorkingDirectory, TerminalWorkingDirectoryError,
};
use mimux_models::{ProjectPath, SessionName, terminal::dimensions::TerminalDimensions};

use crate::{
    child_process_log::{ChildProcessVerbosity, run_logged_output, run_logged_status},
    multiplexer::{Multiplexer, MultiplexerError, run_interactive, validated_session_names},
    pty::{ChildSpec, PtyProcess},
};

mod activity;
mod output;
mod server_start;

use server_start::TmuxServerStart;

const DRIVER: &str = "tmux";

fn attach_args(name: &SessionName) -> Vec<String> {
    // Tmux may otherwise bootstrap a server before discovering there is no session to attach.
    vec![
        "-N".to_owned(),
        "attach-session".to_owned(),
        "-t".to_owned(),
        exact_target(name),
    ]
}

fn exact_target(name: &SessionName) -> String {
    format!("={}", name.as_ref())
}

fn attach_or_create_args(name: &SessionName) -> Vec<String> {
    vec![
        "new-session".to_owned(),
        "-A".to_owned(),
        "-s".to_owned(),
        name.as_ref().to_owned(),
    ]
}

fn list_session_names(executable: &str) -> Result<Vec<SessionName>, String> {
    let output = run_logged_output(
        Command::new(executable).args([
            "list-sessions",
            "-F",
            "#{session_name}:#{session_attached}",
        ]),
        ChildProcessVerbosity::Info,
    )
    .map_err(|error| format!("failed to start tmux: {error}"))?;
    if output.status.success() {
        let stdout = String::from_utf8(output.stdout)
            .map_err(|error| format!("tmux returned non-UTF-8 session names: {error}"))?;
        let raw_names = stdout
            .lines()
            .map(parse_session_line)
            .collect::<Result<Vec<_>, String>>()?;
        return Ok(validated_session_names(raw_names));
    }
    if output.status.code() == Some(1) {
        return Ok(Vec::new());
    }
    Err(output_failure("list sessions", &output))
}

fn parse_session_line(line: &str) -> Result<String, String> {
    let (name, attached) = line
        .split_once(':')
        .ok_or_else(|| "tmux returned a session without an attached-client count".to_owned())?;
    attached
        .parse::<usize>()
        .map_err(|error| format!("tmux returned an invalid attached-client count: {error}"))?;
    Ok(name.to_owned())
}

fn session_exists(executable: &str, name: &SessionName) -> Result<bool, String> {
    let output = run_logged_output(
        Command::new(executable).args(["has-session", "-t", &exact_target(name)]),
        ChildProcessVerbosity::Info,
    )
    .map_err(|error| format!("failed to start tmux: {error}"))?;
    match output.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(output_failure("inspect session", &output)),
    }
}

fn delete_session(executable: &str, name: &SessionName) -> anyhow::Result<bool> {
    let presence = run_session_command(executable, "has-session", name)?;
    match presence.code() {
        Some(0) => {}
        Some(1) => return Ok(false),
        _ => anyhow::bail!("tmux session inspection failed: {presence}"),
    }
    let deleted = run_session_command(executable, "kill-session", name)?;
    anyhow::ensure!(deleted.success(), "tmux session deletion failed: {deleted}");
    Ok(true)
}

fn run_session_command(
    executable: &str,
    operation: &str,
    name: &SessionName,
) -> anyhow::Result<std::process::ExitStatus> {
    use std::{
        process::Stdio,
        time::{Duration, Instant},
    };

    use crate::child_process_log::{ChildExit, ChildProcessLog};

    let mut command = Command::new(executable);
    command.args([operation, "-t", &exact_target(name)]);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let log = ChildProcessLog::for_command(&command, ChildProcessVerbosity::Info);
    let mut child = command
        .spawn()
        .inspect_err(|error| log.spawn_failed(error))?;
    let pid = Some(child.id());
    log.spawned(pid);
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        if let Some(status) = child.try_wait()? {
            log.exited(pid, &ChildExit::from(status));
            return Ok(status);
        }
        if Instant::now() >= deadline {
            log.signaled(pid, "kill");
            child.kill()?;
            let status = child.wait()?;
            log.exited(pid, &ChildExit::from(status));
            anyhow::bail!("tmux {operation} timed out");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn session_working_directory(executable: &str, name: &SessionName) -> anyhow::Result<PathBuf> {
    let target = format!("{}:", exact_target(name));
    let output = run_logged_output(
        Command::new(executable).args([
            "display-message",
            "-p",
            "-t",
            target.as_str(),
            "#{pane_current_path}",
        ]),
        // At info, viewing the server log feeds each lookup back into quick-read detection.
        ChildProcessVerbosity::Debug,
    )
    .map_err(|error| anyhow::anyhow!("failed to start tmux: {error}"))?;
    anyhow::ensure!(
        output.status.success(),
        "{}",
        output_failure("inspect pane working directory", &output)
    );
    let directory = String::from_utf8(output.stdout)
        .map_err(|error| anyhow::anyhow!("tmux returned a non-UTF-8 working directory: {error}"))?;
    let directory = PathBuf::from(directory.trim());
    anyhow::ensure!(
        directory.is_absolute(),
        "tmux returned a relative working directory"
    );
    Ok(directory)
}

struct TmuxWorkingDirectory {
    executable: String,
    session_name: SessionName,
}

impl TerminalWorkingDirectory for TmuxWorkingDirectory {
    fn current_directory(&self) -> Result<PathBuf, TerminalWorkingDirectoryError> {
        session_working_directory(&self.executable, &self.session_name)
            .map_err(TerminalWorkingDirectoryError::Inspection)
    }
}

struct TmuxTerminalSession {
    process: PtyProcess,
    working_directory: Arc<TmuxWorkingDirectory>,
}

impl TerminalSession for TmuxTerminalSession {
    fn take_io(&mut self) -> Option<mimux_application::ports::TerminalIo> {
        self.process.take_io()
    }

    fn working_directory(&self) -> Arc<dyn TerminalWorkingDirectory> {
        self.working_directory.clone()
    }

    fn resize(&self, cols: u16, rows: u16) -> anyhow::Result<()> {
        self.process.resize(cols, rows)
    }

    fn shutdown(self: Box<Self>) {
        self.process.shutdown();
    }
}

fn create_project_session(
    executable: &str,
    name: &SessionName,
    directory: &ProjectPath,
) -> Result<(), MuxClientError> {
    create_project_session_with_start(executable, TmuxServerStart::production(), name, directory)
}

fn create_project_session_with_start(
    executable: &str,
    server_start: TmuxServerStart,
    name: &SessionName,
    directory: &ProjectPath,
) -> Result<(), MuxClientError> {
    if session_exists(executable, name).map_err(|message| MuxClientError::Inspection { message })? {
        return Err(MuxClientError::AlreadyExists {
            session_name: name.clone(),
        });
    }

    let output = run_logged_output(
        server_start.command(executable).args([
            "new-session",
            "-d",
            "-s",
            name.as_ref(),
            "-c",
            &directory.to_string(),
        ]),
        ChildProcessVerbosity::Info,
    )
    .map_err(|error| MuxClientError::Creation {
        message: format!("failed to start tmux: {error}"),
    })?;
    if output.status.success() {
        return Ok(());
    }
    if session_exists(executable, name).unwrap_or(false) {
        return Err(MuxClientError::AlreadyExists {
            session_name: name.clone(),
        });
    }
    Err(MuxClientError::Creation {
        message: output_failure("create session", &output),
    })
}

fn output_failure(action: &str, output: &Output) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr);
    format!(
        "tmux failed to {action} with {}: {}",
        output.status,
        stderr.trim()
    )
}

/// Inspects and attaches existing tmux sessions.
///
/// # Examples
///
/// ```
/// use mimux_infra::tmux::TmuxTerminalClient;
///
/// let client = TmuxTerminalClient {
///     tmux_bin: "tmux".to_owned(),
///     home: "/home/user".into(),
/// };
/// assert_eq!(client.tmux_bin, "tmux");
/// ```
#[derive(Debug, Clone)]
pub struct TmuxTerminalClient {
    /// Stores the tmux executable or executable name.
    pub tmux_bin: String,
    /// Stores the neutral working directory used by attach clients.
    pub home: std::path::PathBuf,
}

/// Runs project-scoped tmux inspection and creation commands.
#[derive(Debug, Clone)]
pub struct TmuxMuxClient {
    pub tmux_bin: String,
}

impl MuxClient for TmuxMuxClient {
    async fn session_names(&self) -> Result<Vec<SessionName>, MuxClientError> {
        let executable = self.tmux_bin.clone();
        tokio::task::spawn_blocking(move || list_session_names(&executable))
            .await
            .map_err(|error| MuxClientError::Inspection {
                message: format!("tmux inspection task failed: {error}"),
            })?
            .map_err(|message| MuxClientError::Inspection { message })
    }

    async fn create_session(
        &self,
        session_name: &SessionName,
        directory: &ProjectPath,
    ) -> Result<(), MuxClientError> {
        let executable = self.tmux_bin.clone();
        let session_name = session_name.clone();
        let directory = directory.clone();
        tokio::task::spawn_blocking(move || {
            create_project_session(&executable, &session_name, &directory)
        })
        .await
        .map_err(|error| MuxClientError::Creation {
            message: format!("tmux creation task failed: {error}"),
        })?
    }
}

impl TerminalClient for TmuxTerminalClient {
    fn delete(&self, session_name: &SessionName) -> Result<bool, TerminalClientError> {
        delete_session(&self.tmux_bin, session_name).map_err(TerminalClientError::Deletion)
    }

    fn session_names(&self) -> Result<Vec<SessionName>, TerminalClientError> {
        list_session_names(&self.tmux_bin)
            .map_err(anyhow::Error::msg)
            .map_err(TerminalClientError::Inspection)
    }

    fn target_exists(&self, target: &TerminalTarget) -> Result<bool, TerminalClientError> {
        let TerminalTarget::MultiplexerSession { session_name } = target else {
            return Err(TerminalClientError::UnsupportedTarget {
                adapter: DRIVER,
                target_kind: "project shell",
            });
        };
        session_exists(&self.tmux_bin, session_name)
            .map_err(anyhow::Error::msg)
            .map_err(TerminalClientError::Inspection)
    }

    fn open(
        &self,
        target: &TerminalTarget,
        dimensions: TerminalDimensions,
    ) -> Result<Box<dyn TerminalSession>, TerminalClientError> {
        let TerminalTarget::MultiplexerSession { session_name } = target else {
            return Err(TerminalClientError::UnsupportedTarget {
                adapter: DRIVER,
                target_kind: "project shell",
            });
        };
        let spec = ChildSpec {
            program: self.tmux_bin.clone(),
            args: attach_args(session_name),
        };
        let process =
            PtyProcess::spawn(&spec, &self.home, dimensions).map_err(TerminalClientError::Open)?;
        Ok(Box::new(TmuxTerminalSession {
            process,
            working_directory: Arc::new(TmuxWorkingDirectory {
                executable: self.tmux_bin.clone(),
                session_name: session_name.clone(),
            }),
        }))
    }

    fn create(&self, target: &TerminalTarget) -> Result<(), TerminalClientError> {
        Err(TerminalClientError::UnsupportedTarget {
            adapter: DRIVER,
            target_kind: match target {
                TerminalTarget::MultiplexerSession { .. } => "detached multiplexer session",
                TerminalTarget::ProjectShell { .. } => "project shell",
            },
        })
    }
}

impl Multiplexer for TmuxTerminalClient {
    fn live_sessions(&self) -> Vec<SessionName> {
        list_session_names(&self.tmux_bin).unwrap_or_default()
    }

    fn label(&self) -> &'static str {
        DRIVER
    }

    fn executable(&self) -> &str {
        &self.tmux_bin
    }

    fn executable_on_path(&self) -> bool {
        run_logged_status(
            Command::new(&self.tmux_bin)
                .arg("-V")
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null()),
            ChildProcessVerbosity::Debug,
        )
        .is_ok_and(|status| status.success())
    }

    fn attach_or_create(&self, raw_name: &str) -> Result<(), MultiplexerError> {
        attach_or_create(&self.tmux_bin, TmuxServerStart::production(), raw_name)
    }
}

fn attach_or_create(
    executable: &str,
    server_start: TmuxServerStart,
    raw_name: &str,
) -> Result<(), MultiplexerError> {
    let name = SessionName::try_new(raw_name.to_owned())?;
    let mut command = server_start.command(executable);
    command.args(attach_or_create_args(&name));
    run_interactive(DRIVER, &mut command)
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use std::os::unix::fs::symlink;

    use super::*;

    #[cfg(unix)]
    const FIXTURE_TMUX_RUNNER: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/tmux");

    fn name(raw: &str) -> SessionName {
        SessionName::try_new(raw.to_owned()).unwrap()
    }

    #[cfg(unix)]
    pub(super) fn fixture_tmux(script: &str) -> (tempfile::TempDir, String) {
        let directory = tempfile::tempdir().unwrap();
        let executable = directory.path().join("tmux");
        let behavior = directory.path().join("tmux.fixture");
        std::fs::write(behavior, format!("{script}\n")).unwrap();

        // The inode passed to execve is never opened for writing by the test process. A
        // writable descriptor for a runtime-written executable can be inherited across a
        // parallel fork and cause ETXTBSY even after the creating thread closes it.
        symlink(FIXTURE_TMUX_RUNNER, &executable).unwrap();
        let executable = executable.to_string_lossy().into_owned();
        (directory, executable)
    }

    #[test]
    fn attach_existing_never_creates_a_session() {
        assert_eq!(
            attach_args(&name("work")),
            ["-N", "attach-session", "-t", "=work"]
        );
    }

    #[cfg(unix)]
    #[test]
    fn working_directory_queries_the_named_sessions_active_pane() {
        let directory = tempfile::tempdir().unwrap();
        let expected = directory.path().to_string_lossy();
        let script = format!(
            r#"
case "$*" in
  'display-message -p -t =work: #{{pane_current_path}}') printf '%s\n' '{expected}'; exit 0 ;;
  *) exit 64 ;;
esac
"#,
        );
        let (_fixture, executable) = fixture_tmux(&script);

        assert_eq!(
            session_working_directory(&executable, &name("work")).unwrap(),
            directory.path()
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn session_creation_uses_an_unnamed_systemd_user_scope() {
        let mut command = TmuxServerStart::production().command("tmux");
        command.args(attach_or_create_args(&name("work")));

        assert_eq!(command.get_program(), "systemd-run");
        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            [
                "--user",
                "--scope",
                "--quiet",
                "--collect",
                "--same-dir",
                "--description",
                "Mimux tmux server",
                "--",
                "tmux",
                "new-session",
                "-A",
                "-s",
                "work",
            ]
        );
        assert!(!command.get_args().any(|argument| argument == "--unit"));
    }

    #[cfg(unix)]
    #[test]
    fn existence_check_distinguishes_present_and_absent_sessions() {
        let present = TmuxTerminalClient {
            tmux_bin: "/bin/true".to_owned(),
            home: "/".into(),
        };
        let absent = TmuxTerminalClient {
            tmux_bin: "/bin/false".to_owned(),
            home: "/".into(),
        };

        let target = TerminalTarget::MultiplexerSession {
            session_name: name("work"),
        };
        assert!(matches!(present.target_exists(&target), Ok(true)));
        assert!(matches!(absent.target_exists(&target), Ok(false)));
    }

    #[test]
    fn existence_check_reports_process_start_failure() {
        let client = TmuxTerminalClient {
            tmux_bin: "/no/such/mimux-test-tmux".to_owned(),
            home: "/".into(),
        };

        assert!(matches!(
            client.target_exists(&TerminalTarget::MultiplexerSession {
                session_name: name("work")
            }),
            Err(TerminalClientError::Inspection(_))
        ));
    }

    #[test]
    fn attach_or_create_uses_atomic_session_selection() {
        assert_eq!(
            attach_or_create_args(&name("work")),
            ["new-session", "-A", "-s", "work"]
        );
    }

    #[test]
    fn session_list_validation_rejects_non_exact_raw_identities() {
        let names = validated_session_names(vec![
            "work".to_owned(),
            " work ".to_owned(),
            "bad.name".to_owned(),
        ]);

        assert_eq!(
            names.iter().map(AsRef::<str>::as_ref).collect::<Vec<_>>(),
            ["work"]
        );
    }

    #[test]
    fn attach_or_create_rejects_an_invalid_name() {
        let client = TmuxTerminalClient {
            tmux_bin: "/bin/true".to_owned(),
            home: "/".into(),
        };

        assert!(client.attach_or_create("").is_err());
    }

    #[test]
    fn attach_or_create_reports_process_start_failure() {
        let error = attach_or_create(
            "/no/such/mimux-test-tmux",
            TmuxServerStart::direct(),
            "work",
        )
        .unwrap_err();

        assert!(error.to_string().contains("failed to start tmux"));
    }

    #[cfg(unix)]
    #[test]
    fn attach_or_create_reports_unsuccessful_exit() {
        let error = attach_or_create("/bin/false", TmuxServerStart::direct(), "work").unwrap_err();

        assert!(error.to_string().contains("tmux exited with"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn project_adapter_lists_exact_names_and_creates_with_an_exact_target_directory() {
        let (fixture, executable) = fixture_tmux(
            r#"
printf '%s\n' "$*" >> "${0}.calls"
case "$*" in
  'list-sessions -F #{session_name}:#{session_attached}') printf 'mux:0\nbad.name:0\nmux-2:1\n'; exit 0 ;;
  'has-session -t =existing') exit 0 ;;
  'has-session -t =new') exit 1 ;;
  'new-session -d -s new -c /projects/mux') exit 0 ;;
  *) exit 64 ;;
esac
"#,
        );
        let client = TmuxMuxClient {
            tmux_bin: executable.clone(),
        };

        let names = client.session_names().await.unwrap();
        assert_eq!(
            names.iter().map(AsRef::<str>::as_ref).collect::<Vec<_>>(),
            ["mux", "mux-2"]
        );
        let existing = client
            .create_session(
                &name("existing"),
                &ProjectPath::try_new("/projects/mux").unwrap(),
            )
            .await
            .unwrap_err();
        assert!(matches!(
            existing,
            MuxClientError::AlreadyExists { session_name }
                if session_name == name("existing")
        ));
        create_project_session_with_start(
            &executable,
            TmuxServerStart::direct(),
            &name("new"),
            &ProjectPath::try_new("/projects/mux").unwrap(),
        )
        .unwrap();

        let calls = std::fs::read_to_string(format!("{executable}.calls")).unwrap();
        assert_eq!(
            calls,
            "list-sessions -F #{session_name}:#{session_attached}\n\
             has-session -t =existing\n\
             has-session -t =new\n\
             new-session -d -s new -c /projects/mux\n"
        );
        drop(fixture);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn project_adapter_preserves_start_and_creation_failures() {
        let missing = TmuxMuxClient {
            tmux_bin: "/no/such/mimux-test-tmux".to_owned(),
        };
        assert!(matches!(
            missing.session_names().await,
            Err(MuxClientError::Inspection { .. })
        ));

        let (_fixture, executable) = fixture_tmux(
            r#"
case "$*" in
  'has-session -t =new') exit 1 ;;
  'new-session -d -s new -c /projects/mux') exit 2 ;;
  *) exit 64 ;;
esac
"#,
        );
        assert!(matches!(
            create_project_session_with_start(
                &executable,
                TmuxServerStart::direct(),
                &name("new"),
                &ProjectPath::try_new("/projects/mux").unwrap(),
            ),
            Err(MuxClientError::Creation { .. })
        ));
    }
}
