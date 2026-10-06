//! Zellij commands for the shared multiplexer adapter.

use std::process::Command;

use mimux_models::{ProjectPath, SessionName, files::AbsolutePath, terminal::TerminalVisibility};

use crate::{
    child_process_log::ChildProcessVerbosity,
    multiplexer::{
        driver::MultiplexerDriver, output_failure, run_bounded,
        server_start::MultiplexerServerStart,
    },
};

mod panes;

const NO_ACTIVE_SESSIONS: &str = "No active zellij sessions found.";

/// Drives the `zellij` executable.
///
/// # Examples
///
/// ```
/// use mimux_infra::{multiplexer::MultiplexerAdapter, zellij::Zellij};
///
/// let adapter = MultiplexerAdapter::new(Zellij::default(), "/home/user".into());
/// ```
#[derive(Clone, Copy, Debug)]
pub struct Zellij {
    executable: &'static str,
}

impl Default for Zellij {
    fn default() -> Self {
        Self {
            executable: "zellij",
        }
    }
}

impl Zellij {
    #[cfg(test)]
    pub(crate) const fn at(executable: &'static str) -> Self {
        Self { executable }
    }

    fn session_action_output(
        &self,
        name: &SessionName,
        action: &[&str],
    ) -> anyhow::Result<Vec<u8>> {
        let output = run_bounded(
            Self::LABEL,
            self.command(None)
                .args(["--session", name.as_ref(), "action"])
                .args(action),
            // At info, viewing the server log feeds each lookup back into quick-read detection.
            ChildProcessVerbosity::Debug,
        )
        .map_err(anyhow::Error::msg)?;
        anyhow::ensure!(
            output.status.success(),
            "{}",
            output_failure(Self::LABEL, "inspect session panes", &output)
        );
        Ok(output.stdout)
    }
}

/// Keeps running sessions from `zellij list-sessions --no-formatting`.
///
/// Each line starts with the session name. Serialized sessions that zellij can resurrect carry an
/// `(EXITED` marker and have no server to attach to.
fn parse_live_session_names(raw: &str) -> Vec<String> {
    raw.lines()
        .filter(|line| !line.contains("(EXITED"))
        .filter_map(|line| line.split_whitespace().next())
        .map(str::to_owned)
        .collect()
}

impl MultiplexerDriver for Zellij {
    const LABEL: &'static str = "zellij";
    const VERSION_FLAG: &'static str = "--version";

    fn executable(&self) -> &'static str {
        self.executable
    }

    /// Zellij parses a leading `-` as an option, and `--` makes `attach --create-background`
    /// start a randomly named session instead.
    fn addresses(name: &SessionName) -> bool {
        !name.as_ref().starts_with('-')
    }

    fn list_session_names(&self) -> Result<Vec<String>, String> {
        let output = run_bounded(
            Self::LABEL,
            self.command(None)
                .args(["list-sessions", "--no-formatting"]),
            ChildProcessVerbosity::Info,
        )?;
        if output.status.success() {
            let stdout = String::from_utf8(output.stdout)
                .map_err(|error| format!("zellij returned non-UTF-8 session names: {error}"))?;
            return Ok(parse_live_session_names(&stdout));
        }
        // Zellij uses exit 1 for both absence and I/O failures and exposes no structured result.
        // Only its complete no-session notice establishes absence at this external boundary.
        if output.status.code() == Some(1)
            && String::from_utf8_lossy(&output.stderr).trim() == NO_ACTIVE_SESSIONS
        {
            return Ok(Vec::new());
        }
        Err(output_failure(Self::LABEL, "list sessions", &output))
    }

    fn session_working_directory(&self, name: &SessionName) -> anyhow::Result<AbsolutePath> {
        let tabs = self.session_action_output(name, &["list-tabs", "--json"])?;
        let panes = self.session_action_output(name, &["list-panes", "--json", "--all"])?;
        let tabs = serde_json::from_slice::<Vec<panes::ZellijTab>>(&tabs)?;
        let panes = serde_json::from_slice::<Vec<panes::ZellijPane>>(&panes)?;
        panes::active_pane_working_directory(&tabs, panes)
            .ok_or_else(|| anyhow::anyhow!("zellij reported no focused terminal pane"))
    }

    fn attach_args(name: &SessionName, _visibility: TerminalVisibility) -> Vec<String> {
        // Without `--create`, zellij refuses names that do not match a session exactly.
        vec!["attach".to_owned(), name.as_ref().to_owned()]
    }

    fn attach_or_create_command(
        &self,
        server_start: MultiplexerServerStart,
        name: &SessionName,
    ) -> Command {
        let mut command = self.command(Some(server_start));
        command.args(["attach", "--create", name.as_ref()]);
        command
    }

    fn create_session_command(
        &self,
        server_start: MultiplexerServerStart,
        name: &SessionName,
        directory: &ProjectPath,
    ) -> Command {
        let mut command = self.command(Some(server_start));
        // The first pane starts in the creating process's directory.
        command
            .args(["attach", "--create-background", name.as_ref()])
            .current_dir(directory);
        command
    }

    fn delete_session_command(&self, name: &SessionName) -> Command {
        let mut command = self.command(None);
        command.args(["delete-session", "--force", name.as_ref()]);
        command
    }
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use mimux_application::ports::{TerminalClient, TerminalClientError};

    use super::*;
    #[cfg(unix)]
    use crate::multiplexer::tests::fixture_executable;
    use crate::multiplexer::{Multiplexer as _, MultiplexerAdapter, MultiplexerError};

    fn name(raw: &str) -> SessionName {
        SessionName::try_new(raw.to_owned()).unwrap()
    }

    fn adapter(executable: &'static str) -> MultiplexerAdapter<Zellij> {
        MultiplexerAdapter::direct(Zellij::at(executable))
    }

    #[test]
    fn attach_existing_never_creates_a_session() {
        assert_eq!(
            Zellij::attach_args(&name("work"), TerminalVisibility::Hidden),
            ["attach", "work"]
        );
    }

    #[test]
    fn session_list_keeps_running_sessions_only() {
        let raw = "\
vm-tools [Created 7days 5h ago] (EXITED - attach to resurrect)
crm [Created 11h 30m 2s ago]
pwf [Created 11h 10m 9s ago] (current)
";

        assert_eq!(parse_live_session_names(raw), ["crm", "pwf"]);
        assert_eq!(parse_live_session_names(""), Vec::<String>::new());
    }

    #[test]
    fn attach_or_create_rejects_names_zellij_cannot_address() {
        assert!(matches!(
            adapter("zellij").attach_or_create(&name("-work")),
            Err(MultiplexerError::Name(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn dash_prefixed_sessions_are_neither_listed_nor_created() {
        let (_fixture, executable) = fixture_executable(
            Zellij::LABEL,
            r"
case $* in
  'list-sessions --no-formatting') printf '%s\n' '-dash [Created 1s ago]' 'work [Created 1s ago]'; exit 0 ;;
  *) exit 64 ;;
esac
",
        );
        let client = adapter(executable);

        assert_eq!(client.session_names().unwrap(), [name("work")]);
        assert!(matches!(
            client.create(&name("-dash"), &ProjectPath::try_new("/".into()).unwrap()),
            Err(TerminalClientError::Creation(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn session_list_treats_the_no_session_notice_as_empty_and_other_failures_as_errors() {
        let (_empty, empty) = fixture_executable(
            Zellij::LABEL,
            r"printf '%s\n' 'No active zellij sessions found.' >&2; exit 1",
        );
        assert_eq!(
            Zellij::at(empty).list_session_names().unwrap(),
            Vec::<String>::new()
        );

        let (_failing, failing) =
            fixture_executable(Zellij::LABEL, r"printf 'socket error\n' >&2; exit 1");
        assert!(
            Zellij::at(failing)
                .list_session_names()
                .unwrap_err()
                .contains("socket error")
        );
        assert!(
            Zellij::at("/no/such/mimux-test-zellij")
                .list_session_names()
                .is_err()
        );
    }

    #[cfg(unix)]
    #[test]
    fn deletion_force_deletes_only_a_running_session() {
        let (fixture, executable) = fixture_executable(
            Zellij::LABEL,
            r#"
printf '%s\n' "$*" >> "${0}.calls"
case "$*" in
  'list-sessions --no-formatting') printf 'work [Created 1s ago]\n'; exit 0 ;;
  'delete-session --force work') exit 0 ;;
  *) exit 64 ;;
esac
"#,
        );

        let client = adapter(executable);
        assert!(client.delete(&name("work")).unwrap());
        assert!(!client.delete(&name("gone")).unwrap());
        assert_eq!(
            std::fs::read_to_string(format!("{executable}.calls")).unwrap(),
            "list-sessions --no-formatting\n\
             delete-session --force work\n\
             list-sessions --no-formatting\n"
        );
        drop(fixture);
    }

    #[cfg(unix)]
    #[test]
    fn working_directory_reads_the_named_sessions_focused_pane() {
        let (_fixture, executable) = fixture_executable(
            Zellij::LABEL,
            r#"
case "$*" in
  '--session work action list-tabs --json')
    printf '[{"position":0,"active":true,"are_floating_panes_visible":false}]\n'; exit 0 ;;
  '--session work action list-panes --json --all')
    printf '[{"is_plugin":false,"is_focused":true,"is_floating":false,"exited":false,"tab_position":0,"pane_cwd":"/projects/mux"}]\n'; exit 0 ;;
  *) exit 64 ;;
esac
"#,
        );

        let driver = Zellij::at(executable);
        assert_eq!(
            driver
                .session_working_directory(&name("work"))
                .unwrap()
                .as_path(),
            std::path::Path::new("/projects/mux")
        );
        assert!(driver.session_working_directory(&name("other")).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn project_adapter_lists_exact_names_and_creates_in_the_project_directory() {
        let project = tempfile::tempdir().unwrap();
        let project_path = ProjectPath::try_new(project.path().to_path_buf()).unwrap();
        let (fixture, executable) = fixture_executable(
            Zellij::LABEL,
            r#"
printf '%s|%s\n' "$*" "$PWD" >> "${0}.calls"
case "$*" in
  'list-sessions --no-formatting') printf 'mux [Created 1s ago]\nbad.name [Created 1s ago]\nexisting [Created 1s ago]\n'; exit 0 ;;
  'attach --create-background new') exit 0 ;;
  *) exit 64 ;;
esac
"#,
        );
        let client = adapter(executable);

        let names = client.session_names().unwrap();
        assert_eq!(
            names.iter().map(AsRef::<str>::as_ref).collect::<Vec<_>>(),
            ["mux", "existing"]
        );
        let existing = client.create(&name("existing"), &project_path).unwrap_err();
        assert!(matches!(
            existing,
            TerminalClientError::AlreadyExists { session_name }
                if session_name == name("existing")
        ));
        client.create(&name("new"), &project_path).unwrap();

        let calls = std::fs::read_to_string(format!("{executable}.calls")).unwrap();
        let calls = calls.lines().collect::<Vec<_>>();
        assert_eq!(calls.len(), 4);
        assert!(
            calls[..3]
                .iter()
                .all(|call| call.starts_with("list-sessions --no-formatting|"))
        );
        assert_eq!(
            calls[3],
            format!(
                "attach --create-background new|{}",
                project.path().display()
            )
        );
        drop(fixture);
    }

    #[cfg(unix)]
    #[test]
    fn project_creation_reports_an_unsuccessful_exit() {
        let (_fixture, executable) = fixture_executable(
            Zellij::LABEL,
            r#"
case "$*" in
  'list-sessions --no-formatting') printf '%s\n' 'No active zellij sessions found.' >&2; exit 1 ;;
  'attach --create-background new') printf 'no server\n' >&2; exit 2 ;;
  *) exit 64 ;;
esac
"#,
        );

        assert!(matches!(
            adapter(executable).create(&name("new"), &ProjectPath::try_new("/".into()).unwrap()),
            Err(TerminalClientError::Creation(_))
        ));
    }
}
