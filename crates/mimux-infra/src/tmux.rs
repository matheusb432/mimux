//! Tmux commands for the shared multiplexer adapter.

use std::{
    path::Path,
    process::{Command, ExitStatus},
    sync::Arc,
};

use anyhow::Context as _;
use mimux_models::{
    ProjectPath, SessionName,
    files::AbsolutePath,
    terminal::{TerminalCell, TerminalInstancePort, TerminalVisibility},
    terminal_activity::TerminalPaneId,
};
use server_socket::TmuxServerSocket;

use crate::{
    child_process_log::ChildProcessVerbosity,
    multiplexer::{
        MultiplexerError, driver::MultiplexerDriver, output_failure, run_bounded, run_interactive,
        server_start::MultiplexerServerStart,
    },
};

pub(crate) mod activity;
mod agent_input;
pub(crate) mod output;
mod panes;
#[cfg(all(test, unix))]
mod private_server;
mod resource_layout;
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
#[derive(Clone, Debug)]
pub struct Tmux {
    executable: Arc<str>,
    server_socket: TmuxServerSocket,
    instance_port: TerminalInstancePort,
}

impl Default for Tmux {
    fn default() -> Self {
        Self::at("tmux")
    }
}

impl Tmux {
    /// Drives `executable`, a path or a program name searched on `PATH`.
    ///
    /// # Examples
    ///
    /// ```
    /// use mimux_infra::{multiplexer::MultiplexerAdapter, tmux::Tmux};
    ///
    /// let tmux = Tmux::at("/usr/local/bin/tmux");
    /// let adapter = MultiplexerAdapter::new(tmux, "/home/user".into());
    /// ```
    #[must_use]
    pub fn at(executable: impl Into<Arc<str>>) -> Self {
        Self {
            executable: executable.into(),
            server_socket: TmuxServerSocket::Default,
            instance_port: TerminalInstancePort::default(),
        }
    }

    /// Starts sessions whose shells reach the server instance `instance_port` names.
    #[must_use]
    pub fn with_instance_port(self, instance_port: TerminalInstancePort) -> Self {
        Self {
            instance_port,
            ..self
        }
    }

    /// Adds the variables a new session's shells take to a `new-session` command.
    fn add_session_environment(&self, command: &mut Command) {
        if let Some((name, value)) = self.instance_port.variable() {
            command.arg("-e").arg(format!("{name}={value}"));
        }
    }

    #[cfg(all(test, unix))]
    fn with_server_socket(self, path: &'static std::path::Path) -> Self {
        Self {
            server_socket: TmuxServerSocket::At(path),
            ..self
        }
    }

    /// Attaches to the session or creates it in the calling terminal's directory, in one step.
    fn attach_or_create_command(
        &self,
        server_start: MultiplexerServerStart,
        name: &SessionName,
    ) -> Command {
        let mut command = self.command(Some(server_start));
        command.args(["-u", "new-session", "-A", "-s", name.as_ref()]);
        self.add_session_environment(&mut command);
        command
    }

    /// Reports whether an unsuccessful tmux client exit only means that no server is running.
    ///
    /// Without a server there are no sessions or panes, so listing commands succeed empty.
    fn exit_means_no_server(&self, status: ExitStatus) -> bool {
        status.code() == Some(1) && self.server_socket.is_unanswered()
    }
}

/// The socket of the tmux server this machine's sessions run on.
#[cfg(unix)]
#[must_use]
pub fn default_server_socket_path() -> std::path::PathBuf {
    server_socket::default_path()
}

fn exact_target(name: &SessionName) -> String {
    format!("={}", name.as_ref())
}

/// A client flagged `ignore-size` stops sizing its windows while unflagged clients remain.
pub(crate) const fn size_flag(visibility: TerminalVisibility) -> &'static str {
    match visibility {
        TerminalVisibility::Shown => "!ignore-size",
        TerminalVisibility::Hidden => "ignore-size",
    }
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

/// Places each pane of a session's current window as its clients draw it, ending with the
/// directory, which may hold spaces.
const PANE_PLACEMENT_FORMAT: &str = "#{status} #{status-position} #{window_zoomed_flag} \
     #{pane_active} #{pane_left} #{pane_top} #{pane_right} #{pane_bottom} #{pane_current_path}";

/// Picks the directory of the pane drawn at `cell` from `list-panes` lines in
/// [`PANE_PLACEMENT_FORMAT`]. A status line at the top moves every pane down by its rows, and a
/// zoomed window draws only its active pane, over the others' places.
fn pane_directory_at(listing: &str, cell: TerminalCell) -> Option<AbsolutePath> {
    listing.lines().find_map(|line| {
        let fields = line.splitn(9, ' ').collect::<Vec<_>>();
        let &[
            status,
            position,
            zoomed,
            active,
            left,
            top,
            right,
            bottom,
            directory,
        ] = fields.as_slice()
        else {
            return None;
        };
        let status_rows = match status {
            "off" => 0,
            "on" => 1,
            rows => rows.parse().ok()?,
        };
        let row = if position == "top" {
            cell.row.checked_sub(status_rows)?
        } else {
            cell.row
        };
        let [left, top, right, bottom] =
            [left, top, right, bottom].map(|edge| edge.parse::<u16>().ok());
        let drawn = (zoomed != "1" || active == "1")
            && (left?..=right?).contains(&cell.column)
            && (top?..=bottom?).contains(&row);
        drawn
            .then(|| AbsolutePath::try_new(directory.into()).ok())
            .flatten()
    })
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
    const SUSPENDS_CLIENTS: bool = true;

    fn executable(&self) -> &str {
        &self.executable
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

    fn session_working_directory(&self, name: &SessionName) -> anyhow::Result<AbsolutePath> {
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
        let mut directory = String::from_utf8(output.stdout).map_err(|error| {
            anyhow::anyhow!("tmux returned a non-UTF-8 working directory: {error}")
        })?;
        directory.truncate(directory.trim_end().len());
        let start = directory.len() - directory.trim_start().len();
        directory.drain(..start);
        AbsolutePath::try_new(directory.into())
            .context("tmux returned a relative working directory")
    }

    fn cell_working_directory(
        &self,
        name: &SessionName,
        cell: TerminalCell,
    ) -> anyhow::Result<Option<AbsolutePath>> {
        let target = format!("{}:", exact_target(name));
        let output = run_bounded(
            Self::LABEL,
            self.command(None)
                .args(["list-panes", "-t", target.as_str(), "-F"])
                .arg(PANE_PLACEMENT_FORMAT),
            ChildProcessVerbosity::Debug,
        )
        .map_err(anyhow::Error::msg)?;
        anyhow::ensure!(
            output.status.success(),
            "{}",
            output_failure(Self::LABEL, "inspect pane placement", &output)
        );
        let listing = String::from_utf8(output.stdout)
            .map_err(|error| anyhow::anyhow!("tmux listed panes in non-UTF-8 text: {error}"))?;
        Ok(pane_directory_at(&listing, cell))
    }

    fn attach_args(name: &SessionName, visibility: TerminalVisibility) -> Vec<String> {
        // Tmux may otherwise bootstrap a server before discovering there is no session to attach.
        // The browser renderer supports synchronized output, which `xterm-256color` does not
        // advertise. A window target needs the session separator. Smallest keeps phone and
        // desktop input from repeatedly changing the shared application's geometry. Mimux's
        // terminals render UTF-8, which the locale tmux sees may not name, as over a
        // non-interactive ssh command.
        let mut args = [
            "-N",
            "-u",
            "-T",
            "sync",
            "set-option",
            "-w",
            "-t",
            &format!("{}:", exact_target(name)),
            "window-size",
            "smallest",
            ";",
            "attach-session",
        ]
        .map(str::to_owned)
        .to_vec();
        if visibility == TerminalVisibility::Hidden {
            args.extend(["-f".to_owned(), size_flag(visibility).to_owned()]);
        }
        args.extend(["-t".to_owned(), exact_target(name)]);
        args
    }

    fn set_client_visibility(
        &self,
        client_tty: &Path,
        visibility: TerminalVisibility,
    ) -> anyhow::Result<()> {
        let output = run_bounded(
            Self::LABEL,
            self.command(None)
                .arg("refresh-client")
                .arg("-t")
                .arg(client_tty)
                .args(["-f", size_flag(visibility)]),
            ChildProcessVerbosity::Info,
        )
        .map_err(anyhow::Error::msg)?;
        anyhow::ensure!(
            output.status.success(),
            "{}",
            output_failure(Self::LABEL, "change client visibility", &output)
        );
        Ok(())
    }

    /// The client leaves its terminal's modes and alternate screen as tmux found them, then tmux
    /// writes nothing to it until its `SIGCONT` handler asks to be woken, when tmux sets them up
    /// again and redraws the whole screen.
    fn suspend_client(&self, client_tty: &Path) -> anyhow::Result<()> {
        let output = run_bounded(
            Self::LABEL,
            self.command(None)
                .arg("suspend-client")
                .arg("-t")
                .arg(client_tty),
            ChildProcessVerbosity::Info,
        )
        .map_err(anyhow::Error::msg)?;
        anyhow::ensure!(
            output.status.success(),
            "{}",
            output_failure(Self::LABEL, "suspend client", &output)
        );
        Ok(())
    }

    fn redraw_client(&self, client_tty: &Path) -> anyhow::Result<()> {
        let output = run_bounded(
            Self::LABEL,
            self.command(None)
                .arg("refresh-client")
                .arg("-t")
                .arg(client_tty),
            ChildProcessVerbosity::Info,
        )
        .map_err(anyhow::Error::msg)?;
        anyhow::ensure!(
            output.status.success(),
            "{}",
            output_failure(Self::LABEL, "redraw client", &output)
        );
        Ok(())
    }

    fn attach_or_create(
        &self,
        server_start: MultiplexerServerStart,
        name: &SessionName,
        _directory: &Path,
    ) -> Result<(), MultiplexerError> {
        run_interactive(
            Self::LABEL,
            &mut self.attach_or_create_command(server_start, name),
        )
    }

    fn create_session(
        &self,
        server_start: MultiplexerServerStart,
        name: &SessionName,
        directory: &ProjectPath,
    ) -> Result<(), String> {
        let mut command = self.command(Some(server_start));
        command.args([
            "new-session",
            "-d",
            "-s",
            name.as_ref(),
            "-c",
            &directory.to_string(),
        ]);
        self.add_session_environment(&mut command);
        let output = run_bounded(Self::LABEL, &mut command, ChildProcessVerbosity::Info)?;
        if output.status.success() {
            return Ok(());
        }
        Err(output_failure(Self::LABEL, "create session", &output))
    }

    fn delete_session_command(&self, name: &SessionName) -> Command {
        let mut command = self.command(None);
        command.args(["kill-session", "-t", &exact_target(name)]);
        command
    }

    fn delete_session(&self, name: &SessionName) -> anyhow::Result<bool> {
        let output = run_bounded(
            Self::LABEL,
            &mut self.delete_session_command(name),
            ChildProcessVerbosity::Info,
        )
        .map_err(anyhow::Error::msg)?;
        if output.status.success() {
            return Ok(true);
        }
        // Exit 1 also covers server failures; a successful listing proves absence.
        if output.status.code() == Some(1)
            && !self
                .list_session_names()
                .map_err(anyhow::Error::msg)?
                .iter()
                .any(|session| session == name.as_ref())
        {
            return Ok(false);
        }
        Err(anyhow::Error::msg(output_failure(
            Self::LABEL,
            "delete session",
            &output,
        )))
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
            Tmux::attach_args(&name("work"), TerminalVisibility::Shown),
            [
                "-N",
                "-u",
                "-T",
                "sync",
                "set-option",
                "-w",
                "-t",
                "=work:",
                "window-size",
                "smallest",
                ";",
                "attach-session",
                "-t",
                "=work"
            ]
        );
    }

    #[test]
    fn hidden_attachments_start_without_sizing_their_windows() {
        let args = Tmux::attach_args(&name("work"), TerminalVisibility::Hidden);

        assert_eq!(
            args[args.len() - 5..],
            ["attach-session", "-f", "ignore-size", "-t", "=work"]
        );
    }

    #[cfg(unix)]
    #[test]
    fn visibility_changes_toggle_the_clients_size_flag() {
        let (_fixture, executable) = fixture_executable(
            Tmux::LABEL,
            r#"
printf '%s\n' "$*" >> "${0}.calls"
case "$*" in
  'refresh-client -t /dev/pts/7 -f ignore-size'|'refresh-client -t /dev/pts/7 -f !ignore-size') exit 0 ;;
  *) exit 1 ;;
esac
"#,
        );
        let tmux = Tmux::at(executable);
        let client_tty = std::path::Path::new("/dev/pts/7");

        tmux.set_client_visibility(client_tty, TerminalVisibility::Hidden)
            .unwrap();
        tmux.set_client_visibility(client_tty, TerminalVisibility::Shown)
            .unwrap();
        assert!(
            tmux.set_client_visibility(
                std::path::Path::new("/dev/pts/8"),
                TerminalVisibility::Hidden
            )
            .is_err()
        );
        assert_eq!(
            std::fs::read_to_string(format!("{executable}.calls")).unwrap(),
            "refresh-client -t /dev/pts/7 -f ignore-size\n\
             refresh-client -t /dev/pts/7 -f !ignore-size\n\
             refresh-client -t /dev/pts/8 -f ignore-size\n"
        );
    }

    #[cfg(unix)]
    #[test]
    fn redrawing_a_client_refreshes_it_without_flags() {
        let (_fixture, executable) = fixture_executable(
            Tmux::LABEL,
            r#"
printf '%s\n' "$*" >> "${0}.calls"
"#,
        );

        Tmux::at(executable)
            .redraw_client(std::path::Path::new("/dev/pts/7"))
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(format!("{executable}.calls")).unwrap(),
            "refresh-client -t /dev/pts/7\n"
        );
    }

    #[test]
    fn attach_or_create_uses_atomic_session_selection() {
        let command = Tmux::default()
            .attach_or_create_command(MultiplexerServerStart::direct(), &name("work"));

        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            ["-u", "new-session", "-A", "-s", "work"]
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
                .unwrap()
                .as_path(),
            directory.path()
        );
    }

    fn cell(column: u16, row: u16) -> TerminalCell {
        TerminalCell { column, row }
    }

    fn directory_at(listing: &str, cell: TerminalCell) -> Option<String> {
        pane_directory_at(listing, cell).map(|path| path.as_path().display().to_string())
    }

    #[test]
    fn cells_pick_the_pane_drawn_there_below_a_top_status_line() {
        let split = "on bottom 0 1 0 0 39 23 /work/left side\n\
                     on bottom 0 0 41 0 79 23 /work/right\n";
        assert_eq!(
            directory_at(split, cell(10, 5)).as_deref(),
            Some("/work/left side")
        );
        assert_eq!(
            directory_at(split, cell(41, 23)).as_deref(),
            Some("/work/right")
        );
        assert_eq!(directory_at(split, cell(40, 5)), None, "the border");
        assert_eq!(directory_at(split, cell(10, 24)), None, "the status line");

        let top_status = split.replace("on bottom", "2 top");
        assert_eq!(
            directory_at(&top_status, cell(10, 1)),
            None,
            "the status lines"
        );
        assert_eq!(
            directory_at(&top_status, cell(41, 25)).as_deref(),
            Some("/work/right")
        );
        let no_status = split.replace("on bottom", "off top");
        assert_eq!(
            directory_at(&no_status, cell(10, 0)).as_deref(),
            Some("/work/left side")
        );
    }

    #[test]
    fn a_zoomed_window_draws_only_its_active_pane() {
        let zoomed = "on bottom 1 0 0 0 39 23 /work/left\n\
                      on bottom 1 1 0 0 79 23 /work/zoomed\n";
        assert_eq!(
            directory_at(zoomed, cell(10, 5)).as_deref(),
            Some("/work/zoomed")
        );
        assert_eq!(directory_at("on bottom 0 1 0 0 79 23 \n", cell(1, 1)), None);
    }

    #[cfg(unix)]
    #[test]
    fn cell_lookups_list_the_current_windows_panes() {
        let script = format!(
            r#"
case "$*" in
  'list-panes -t =work: -F {PANE_PLACEMENT_FORMAT}') printf '%s\n' 'on bottom 0 1 0 0 79 23 /work' ;;
  *) exit 64 ;;
esac
"#,
        );
        let (_fixture, executable) = fixture_executable(Tmux::LABEL, &script);

        assert_eq!(
            Tmux::at(executable)
                .cell_working_directory(&name("work"), cell(3, 4))
                .unwrap()
                .unwrap()
                .as_path(),
            Path::new("/work")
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
    fn attach_or_create_reports_process_start_failure() {
        let error = adapter("/no/such/mimux-test-tmux")
            .attach_or_create(&name("work"))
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
            .attach_or_create(&name("work"))
            .unwrap_err();

        assert!(
            matches!(error, MultiplexerError::Exit { driver: "tmux", status }
            if status.code() == Some(1))
        );
    }

    #[cfg(unix)]
    #[test]
    fn deletion_attempts_the_exact_target_before_inspecting_failures() {
        let (_fixture, executable) = fixture_executable(
            Tmux::LABEL,
            r#"
printf '%s\n' "$*" >> "${0}.calls"
case "$*" in
  'kill-session -t =work') exit 0 ;;
  'kill-session -t =missing'|'kill-session -t =denied') exit 1 ;;
  'list-sessions -F #{session_name}:#{session_attached}') printf 'work-other:0\ndenied:0\n' ;;
  *) exit 64 ;;
esac
"#,
        );
        let client = adapter(executable);
        assert!(client.delete(&name("work")).unwrap());
        assert_eq!(
            std::fs::read_to_string(format!("{executable}.calls")).unwrap(),
            "kill-session -t =work\n"
        );
        assert!(!client.delete(&name("missing")).unwrap());
        assert!(matches!(
            client.delete(&name("denied")),
            Err(TerminalClientError::Deletion(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn deletion_does_not_treat_an_inspection_failure_as_a_missing_session() {
        let (_fixture, executable) = fixture_executable(
            Tmux::LABEL,
            r#"
case "$1" in
  kill-session) exit 1 ;;
  list-sessions) exit 2 ;;
  *) exit 64 ;;
esac
"#,
        );
        assert!(matches!(
            adapter(executable).delete(&name("work")),
            Err(TerminalClientError::Deletion(_))
        ));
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
        let directory = ProjectPath::try_new("/projects/mux".into()).unwrap();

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

        assert_eq!(tmux.list_session_names().unwrap(), Vec::<String>::new());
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
                &ProjectPath::try_new("/projects/mux".into()).unwrap()
            ),
            Err(TerminalClientError::Creation(_))
        ));
    }
}
