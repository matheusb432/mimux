//! Tmux terminal multiplexer adapter.

use mimux_application::ports::{
    TerminalClient, TerminalClientError, TerminalSession, TerminalTarget,
};
use mimux_models::terminal::SessionName;

use crate::{
    multiplexer::{Multiplexer, MultiplexerError, run_interactive, validated_session_names},
    pty::{ChildSpec, PtyProcess},
};

const DRIVER: &str = "tmux";

fn parse_live_sessions(raw: &str) -> Vec<String> {
    raw.lines()
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .collect()
}

fn list_sessions_args() -> [&'static str; 3] {
    ["list-sessions", "-F", "#{session_name}"]
}

fn attach_args(name: &SessionName) -> Vec<String> {
    vec![
        "attach-session".to_owned(),
        "-t".to_owned(),
        name.as_ref().to_owned(),
    ]
}

fn attach_or_create_args(name: &SessionName) -> Vec<String> {
    vec![
        "new-session".to_owned(),
        "-A".to_owned(),
        "-s".to_owned(),
        name.as_ref().to_owned(),
    ]
}

fn list_sessions(executable: &str) -> Vec<String> {
    std::process::Command::new(executable)
        .args(list_sessions_args())
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| parse_live_sessions(&String::from_utf8_lossy(&output.stdout)))
        .unwrap_or_default()
}

/// Opens login shells and attaches existing tmux sessions.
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

impl TerminalClient for TmuxTerminalClient {
    fn live_sessions(&self) -> Vec<SessionName> {
        validated_session_names(list_sessions(&self.tmux_bin))
    }

    fn open(
        &self,
        target: &TerminalTarget,
    ) -> Result<Box<dyn TerminalSession>, TerminalClientError> {
        let session = match target {
            TerminalTarget::Attach(name) => {
                let spec = ChildSpec {
                    program: self.tmux_bin.clone(),
                    args: attach_args(name),
                };
                PtyProcess::spawn(&spec, &self.home)
            }
            TerminalTarget::LoginShell { cwd } => PtyProcess::spawn_default_shell(cwd),
        }
        .map_err(|error| TerminalClientError::Open {
            message: error.to_string(),
        })?;
        Ok(Box::new(session))
    }
}

impl Multiplexer for TmuxTerminalClient {
    fn label(&self) -> &'static str {
        DRIVER
    }

    fn executable(&self) -> &str {
        &self.tmux_bin
    }

    fn executable_on_path(&self) -> bool {
        std::process::Command::new(&self.tmux_bin)
            .arg("-V")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    }

    fn attach_or_create(&self, raw_name: &str) -> Result<(), MultiplexerError> {
        let name = SessionName::try_new(raw_name.to_owned())?;
        run_interactive(DRIVER, &self.tmux_bin, &attach_or_create_args(&name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(raw: &str) -> SessionName {
        SessionName::try_new(raw.to_owned()).expect("test session name is valid")
    }

    #[test]
    fn list_sessions_args_request_names_only() {
        assert_eq!(
            list_sessions_args(),
            ["list-sessions", "-F", "#{session_name}"]
        );
    }

    #[test]
    fn attach_existing_never_creates_a_session() {
        assert_eq!(attach_args(&name("work")), ["attach-session", "-t", "work"]);
    }

    #[test]
    fn attach_or_create_uses_atomic_session_selection() {
        assert_eq!(
            attach_or_create_args(&name("work")),
            ["new-session", "-A", "-s", "work"]
        );
    }

    #[test]
    fn session_list_parser_keeps_one_name_per_line() {
        assert_eq!(
            parse_live_sessions("work\nnotes\n"),
            ["work".to_owned(), "notes".to_owned()]
        );
    }

    #[test]
    fn session_list_validation_rejects_non_exact_raw_identities() {
        let names = validated_session_names(parse_live_sessions("work\n work \nbad.name\n\n"));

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
        let client = TmuxTerminalClient {
            tmux_bin: "/no/such/mimux-test-tmux".to_owned(),
            home: "/".into(),
        };

        let error = client
            .attach_or_create("work")
            .expect_err("missing executable must fail");

        assert!(error.to_string().contains("failed to start tmux"));
    }

    #[test]
    fn attach_or_create_reports_unsuccessful_exit() {
        let client = TmuxTerminalClient {
            tmux_bin: "/bin/false".to_owned(),
            home: "/".into(),
        };

        let error = client
            .attach_or_create("work")
            .expect_err("unsuccessful command must fail");

        assert!(error.to_string().contains("tmux exited with"));
    }
}
