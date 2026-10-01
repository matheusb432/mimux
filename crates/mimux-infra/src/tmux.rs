//! Tmux commands for the shared multiplexer adapter.

use std::{
    path::PathBuf,
    process::{Command, ExitStatus},
};

use mimux_models::{ProjectPath, SessionName, terminal_activity::TerminalPaneId};
use server_socket::TmuxServerSocket;

use crate::{
    child_process_log::ChildProcessVerbosity,
    multiplexer::{
        driver::MultiplexerDriver, output_failure, run_bounded,
        server_start::MultiplexerServerStart,
    },
};

mod activity;
mod output;
mod server_socket;

/// Drives the `tmux` executable.
///
/// # Examples
///
/// ```
/// use mimux_infra::{multiplexer::MultiplexerAdapter, tmux::Tmux};
///
/// let adapter = MultiplexerAdapter::new(Tmux::default(), "/home/user".into());
/// ```
#[derive(Clone, Copy, Debug)]
pub struct Tmux {
    executable: &'static str,
    server_socket: TmuxServerSocket,
}

impl Default for Tmux {
    fn default() -> Self {
        Self {
            executable: "tmux",
            server_socket: TmuxServerSocket::Default,
        }
    }
}

impl Tmux {
    #[cfg(test)]
    pub(crate) const fn at(executable: &'static str) -> Self {
        Self {
            executable,
            server_socket: TmuxServerSocket::Default,
        }
    }

    #[cfg(all(test, unix))]
    const fn with_server_socket(self, path: &'static std::path::Path) -> Self {
        Self {
            server_socket: TmuxServerSocket::At(path),
            ..self
        }
    }

    /// Reports whether an unsuccessful tmux client exit only means that no server is running.
    ///
    /// Without a server there are no sessions or panes, so listing commands succeed empty.
    fn exit_means_no_server(self, status: ExitStatus) -> bool {
        status.code() == Some(1) && self.server_socket.is_unanswered()
    }
}

fn exact_target(name: &SessionName) -> String {
    format!("={}", name.as_ref())
}

/// Parses the decimal number of a tmux pane id such as `%12`, without its `%`.
fn parse_pane_number(digits: &[u8]) -> Option<TerminalPaneId> {
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(digits)
        .ok()?
        .parse()
        .ok()
        .map(TerminalPaneId::new)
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

impl MultiplexerDriver for Tmux {
    const LABEL: &'static str = "tmux";
    const VERSION_FLAG: &'static str = "-V";

    fn executable(&self) -> &'static str {
        self.executable
    }

    fn list_session_names(&self) -> Result<Vec<String>, String> {
        let output = run_bounded(
            Self::LABEL,
            self.command(None)
                .args(["list-sessions", "-F", "#{session_name}:#{session_attached}"]),
            ChildProcessVerbosity::Info,
        )?;
        if output.status.success() {
            let stdout = String::from_utf8(output.stdout)
                .map_err(|error| format!("tmux returned non-UTF-8 session names: {error}"))?;
            return stdout.lines().map(parse_session_line).collect();
        }
        if self.exit_means_no_server(output.status) {
            return Ok(Vec::new());
        }
        Err(output_failure(Self::LABEL, "list sessions", &output))
    }

    fn session_exists(&self, name: &SessionName) -> Result<bool, String> {
        let output = run_bounded(
            Self::LABEL,
            self.command(None)
                .args(["has-session", "-t", &exact_target(name)]),
            ChildProcessVerbosity::Info,
        )?;
        match output.status.code() {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            _ => Err(output_failure(Self::LABEL, "inspect session", &output)),
        }
    }

    fn session_working_directory(&self, name: &SessionName) -> anyhow::Result<PathBuf> {
        let target = format!("{}:", exact_target(name));
        let output = run_bounded(
            Self::LABEL,
            self.command(None).args([
                "display-message",
                "-p",
                "-t",
                target.as_str(),
                "#{pane_current_path}",
            ]),
            // At info, viewing the server log feeds each lookup back into quick-read detection.
            ChildProcessVerbosity::Debug,
        )
        .map_err(anyhow::Error::msg)?;
        anyhow::ensure!(
            output.status.success(),
            "{}",
            output_failure(Self::LABEL, "inspect pane working directory", &output)
        );
        let directory = String::from_utf8(output.stdout).map_err(|error| {
            anyhow::anyhow!("tmux returned a non-UTF-8 working directory: {error}")
        })?;
        let directory = PathBuf::from(directory.trim());
        anyhow::ensure!(
            directory.is_absolute(),
            "tmux returned a relative working directory"
        );
        Ok(directory)
    }

    fn attach_args(name: &SessionName) -> Vec<String> {
        // Tmux may otherwise bootstrap a server before discovering there is no session to attach.
        vec![
            "-N".to_owned(),
            "attach-session".to_owned(),
            "-t".to_owned(),
            exact_target(name),
        ]
    }

    fn attach_or_create_command(
        &self,
        server_start: MultiplexerServerStart,
        name: &SessionName,
    ) -> Command {
        let mut command = self.command(Some(server_start));
        command.args(["new-session", "-A", "-s", name.as_ref()]);
        command
    }

    fn create_session_command(
        &self,
        server_start: MultiplexerServerStart,
        name: &SessionName,
        directory: &ProjectPath,
    ) -> Command {
        let mut command = self.command(Some(server_start));
        command.args([
            "new-session",
            "-d",
            "-s",
            name.as_ref(),
            "-c",
            &directory.to_string(),
        ]);
        command
    }

    fn delete_session_command(&self, name: &SessionName) -> Command {
        let mut command = self.command(None);
        command.args(["kill-session", "-t", &exact_target(name)]);
        command
    }
}

#[cfg(test)]
mod tests {
    use mimux_application::ports::{TerminalClient as _, TerminalClientError, TerminalTarget};

    use super::*;
    #[cfg(unix)]
    use crate::multiplexer::tests::fixture_executable;
    use crate::multiplexer::{Multiplexer as _, MultiplexerAdapter, MultiplexerError};

    fn name(raw: &str) -> SessionName {
        SessionName::try_new(raw.to_owned()).unwrap()
    }

    fn adapter(executable: &'static str) -> MultiplexerAdapter<Tmux> {
        MultiplexerAdapter::direct(Tmux::at(executable))
    }

    #[test]
    fn attach_existing_never_creates_a_session() {
        assert_eq!(
            Tmux::attach_args(&name("work")),
            ["-N", "attach-session", "-t", "=work"]
        );
    }

    #[test]
    fn attach_or_create_uses_atomic_session_selection() {
        let command = Tmux::default()
            .attach_or_create_command(MultiplexerServerStart::direct(), &name("work"));

        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            ["new-session", "-A", "-s", "work"]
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
        let (_fixture, executable) = fixture_executable(Tmux::LABEL, &script);

        assert_eq!(
            Tmux::at(executable)
                .session_working_directory(&name("work"))
                .unwrap(),
            directory.path()
        );
    }

    #[cfg(unix)]
    #[test]
    fn existence_check_distinguishes_present_and_absent_sessions() {
        let target = TerminalTarget::MultiplexerSession {
            session_name: name("work"),
        };

        assert!(matches!(
            adapter("/usr/bin/true").target_exists(&target),
            Ok(true)
        ));
        assert!(matches!(
            adapter("/usr/bin/false").target_exists(&target),
            Ok(false)
        ));
    }

    #[test]
    fn existence_check_reports_process_start_failure() {
        assert!(matches!(
            adapter("/no/such/mimux-test-tmux").target_exists(
                &TerminalTarget::MultiplexerSession {
                    session_name: name("work")
                }
            ),
            Err(TerminalClientError::Inspection(_))
        ));
    }

    #[test]
    fn attach_or_create_rejects_an_invalid_name() {
        assert!(adapter("/usr/bin/true").attach_or_create("").is_err());
    }

    #[test]
    fn attach_or_create_reports_process_start_failure() {
        let error = adapter("/no/such/mimux-test-tmux")
            .attach_or_create("work")
            .unwrap_err();

        assert!(
            matches!(error, MultiplexerError::Start { driver: "tmux", source }
            if source.kind() == std::io::ErrorKind::NotFound)
        );
    }

    #[cfg(unix)]
    #[test]
    fn attach_or_create_reports_unsuccessful_exit() {
        let error = adapter("/usr/bin/false")
            .attach_or_create("work")
            .unwrap_err();

        assert!(
            matches!(error, MultiplexerError::Exit { driver: "tmux", status }
            if status.code() == Some(1))
        );
    }

    #[cfg(unix)]
    #[test]
    fn project_adapter_lists_exact_names_and_creates_with_an_exact_target_directory() {
        let (fixture, executable) = fixture_executable(
            Tmux::LABEL,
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
        let client = adapter(executable);
        let directory = ProjectPath::try_new("/projects/mux").unwrap();

        let names = client.session_names().unwrap();
        assert_eq!(
            names.iter().map(AsRef::<str>::as_ref).collect::<Vec<_>>(),
            ["mux", "mux-2"]
        );
        let existing = client.create(&name("existing"), &directory).unwrap_err();
        assert!(matches!(
            existing,
            TerminalClientError::AlreadyExists { session_name }
                if session_name == name("existing")
        ));
        client.create(&name("new"), &directory).unwrap();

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
    #[test]
    fn session_listing_is_empty_only_without_a_server() {
        let sockets = tempfile::tempdir().unwrap();
        let socket: &'static std::path::Path = sockets.path().join("default").leak();
        let (_fixture, executable) = fixture_executable(Tmux::LABEL, "exit 1");
        let tmux = Tmux::at(executable).with_server_socket(socket);

        assert!(tmux.list_session_names().unwrap().is_empty());
        let _server = std::os::unix::net::UnixListener::bind(socket).unwrap();
        assert!(tmux.list_session_names().is_err());
    }

    #[cfg(unix)]
    #[test]
    fn project_adapter_preserves_start_and_creation_failures() {
        assert!(matches!(
            adapter("/no/such/mimux-test-tmux").session_names(),
            Err(TerminalClientError::Inspection(_))
        ));

        let (_fixture, executable) = fixture_executable(
            Tmux::LABEL,
            r#"
case "$*" in
  'has-session -t =new') exit 1 ;;
  'new-session -d -s new -c /projects/mux') exit 2 ;;
  *) exit 64 ;;
esac
"#,
        );
        assert!(matches!(
            adapter(executable).create(
                &name("new"),
                &ProjectPath::try_new("/projects/mux").unwrap()
            ),
            Err(TerminalClientError::Creation(_))
        ));
    }
}
