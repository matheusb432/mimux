//! The panes of a machine's multiplexer sessions, which callers find, read, and type into.

use thiserror::Error;

use super::SessionName;
use crate::{
    files::AbsolutePath,
    terminal_activity::{
        TerminalPaneId, TerminalTitle, is_known_shell_program, is_posix_shell_program,
    },
};

/// Bounds the lines one capture reads from the end of a pane's history and screen.
pub const TERMINAL_CAPTURE_LINES_MAX: u16 = 2000;

/// One pane of a session, as the multiplexer lists it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TerminalPane {
    pub id: TerminalPaneId,
    pub window_index: u32,
    /// Whether the session shows this pane: the active pane of its active window.
    pub active: bool,
    /// The process the pane started, usually its shell.
    pub pid: u32,
    /// The pane's foreground process as the multiplexer names it; empty when it names none.
    pub foreground_command: String,
    pub current_directory: Option<AbsolutePath>,
    /// The title a program set; absent when none did.
    pub title: Option<TerminalTitle>,
    /// The program the multiplexer starts in the session's new panes, usually the login shell.
    pub default_shell: Option<AbsolutePath>,
    /// Which process group leads the terminal of the pane's process.
    pub foreground_group: TerminalPaneForegroundGroup,
}

/// Which process group leads a pane's terminal, as the platform tells.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TerminalPaneForegroundGroup {
    /// The pane's own process leads it, so nothing it started holds the terminal.
    Pane,
    /// Another group leads it, such as a script or job the pane's shell runs.
    Other,
    /// The platform does not tell, as without Linux's `/proc`.
    Unknown,
}

impl TerminalPane {
    /// Whether the pane waits at a shell for a command: see [`Self::idle_shell`].
    #[must_use]
    pub fn runs_shell(&self) -> bool {
        self.idle_shell().is_some()
    }

    /// The program name of the shell the pane waits at: unless another process group leads its
    /// terminal, its foreground process when that is a known shell or the program the session
    /// starts in new panes. Where the platform does not tell the group, the name alone decides,
    /// so a script a shell runs, such as `bash build.sh`, then counts as idle.
    #[must_use]
    pub fn idle_shell(&self) -> Option<&str> {
        if self.foreground_group == TerminalPaneForegroundGroup::Other {
            return None;
        }
        let command = self.foreground_command.trim_prefix('-');
        let is_shell = is_known_shell_program(command)
            || (!command.is_empty() && self.default_shell_program() == Some(command));
        is_shell.then_some(command)
    }

    /// The program name of the shell that reads a command typed into the pane: the one it waits
    /// at, else the program the session starts in new panes.
    #[must_use]
    pub fn shell_program(&self) -> Option<&str> {
        self.idle_shell().or_else(|| self.default_shell_program())
    }

    /// Whether [`Self::shell_program`] is of the POSIX family, which reads `sh` command lines.
    #[must_use]
    pub fn has_posix_shell(&self) -> bool {
        self.shell_program().is_some_and(is_posix_shell_program)
    }

    fn default_shell_program(&self) -> Option<&str> {
        self.default_shell
            .as_ref()
            .and_then(|shell| shell.as_path().file_name())
            .and_then(|program| program.to_str())
    }
}

/// One session and its panes, by window and then position.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TerminalSessionPanes {
    pub session_name: SessionName,
    /// The clients attached to the session, such as the terminal tabs that show it.
    pub attached_clients: u32,
    pub panes: Vec<TerminalPane>,
}

impl TerminalSessionPanes {
    /// The session's pane when it is the only one and waits idle at a shell, so nothing runs in
    /// the session, as in every herdr-core session whose shell has no program in its foreground.
    #[must_use]
    pub fn sole_idle_shell_pane(&self) -> Option<&TerminalPane> {
        match self.panes.as_slice() {
            [pane] if pane.runs_shell() => Some(pane),
            _ => None,
        }
    }
}

/// Finds the pane of `session_name` that `pane` names in `sessions`, or the pane the session
/// shows without one.
///
/// # Errors
///
/// Returns an error when no listed session has that name, the session has no such pane, or it
/// shows none.
pub fn find_session_pane<'a>(
    sessions: &'a [TerminalSessionPanes],
    session_name: &SessionName,
    pane: Option<TerminalPaneId>,
) -> Result<&'a TerminalPane, TerminalPaneLookupError> {
    let session = sessions
        .iter()
        .find(|session| session.session_name == *session_name)
        .ok_or_else(|| TerminalPaneLookupError::SessionNotFound(session_name.clone()))?;
    match pane {
        Some(pane) => session
            .panes
            .iter()
            .find(|candidate| candidate.id == pane)
            .ok_or_else(|| TerminalPaneLookupError::PaneNotFound {
                session: session_name.clone(),
                pane,
            }),
        None => session
            .panes
            .iter()
            .find(|candidate| candidate.active)
            .ok_or_else(|| TerminalPaneLookupError::NoActivePane(session_name.clone())),
    }
}

#[derive(Debug, Error, Eq, PartialEq)]
pub enum TerminalPaneLookupError {
    #[error("no session {0} runs")]
    SessionNotFound(SessionName),
    #[error("session {session} has no pane %{}", .pane.get())]
    PaneNotFound {
        session: SessionName,
        pane: TerminalPaneId,
    },
    #[error("session {0} shows no pane")]
    NoActivePane(SessionName),
}

/// How many lines a capture reads from the end of a pane's history and screen.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TerminalCaptureLineCount(u16);

impl TerminalCaptureLineCount {
    /// Accepts from one line up to [`TERMINAL_CAPTURE_LINES_MAX`].
    ///
    /// # Errors
    ///
    /// Returns an error for zero or more lines than the bound.
    pub fn try_new(count: u32) -> Result<Self, TerminalCaptureLineCountError> {
        u16::try_from(count)
            .ok()
            .filter(|count| (1..=TERMINAL_CAPTURE_LINES_MAX).contains(count))
            .map(Self)
            .ok_or(TerminalCaptureLineCountError)
    }

    #[must_use]
    pub const fn get(self) -> u16 {
        self.0
    }
}

#[derive(Debug, Error, Eq, PartialEq)]
#[error("a capture reads from 1 to {TERMINAL_CAPTURE_LINES_MAX} lines")]
pub struct TerminalCaptureLineCountError;

#[cfg(test)]
mod tests {
    use super::*;

    fn session(name: &str) -> SessionName {
        SessionName::try_new(name.to_owned()).unwrap()
    }

    fn pane(id: u32, active: bool, command: &str, default_shell: Option<&str>) -> TerminalPane {
        TerminalPane {
            foreground_group: TerminalPaneForegroundGroup::Unknown,
            id: TerminalPaneId::new(id),
            window_index: 0,
            active,
            pid: 100 + id,
            foreground_command: command.to_owned(),
            current_directory: None,
            title: None,
            default_shell: default_shell.map(|shell| AbsolutePath::try_new(shell.into()).unwrap()),
        }
    }

    fn grouped(pane: TerminalPane, foreground_group: TerminalPaneForegroundGroup) -> TerminalPane {
        TerminalPane {
            foreground_group,
            ..pane
        }
    }

    #[test]
    fn a_pane_runs_a_shell_when_its_foreground_is_a_known_shell_or_the_sessions_default() {
        assert!(pane(0, true, "zsh", None).runs_shell());
        assert!(pane(0, true, "-bash", None).runs_shell());
        assert!(pane(0, true, "oil", Some("/usr/local/bin/oil")).runs_shell());
        assert!(pane(0, true, "-oil", Some("/usr/local/bin/oil")).runs_shell());
        for busy in [
            pane(0, true, "cargo", Some("/usr/bin/zsh")),
            pane(0, true, "claude", None),
            pane(0, true, "", Some("/usr/bin/zsh")),
            pane(0, true, "oil", None),
            pane(0, true, "--bash", None),
        ] {
            assert!(!busy.runs_shell(), "{busy:?}");
        }
    }

    #[test]
    fn a_shell_another_process_group_holds_the_terminal_from_is_busy() {
        let script = pane(0, true, "bash", Some("/usr/bin/zsh"));
        assert!(!grouped(script.clone(), TerminalPaneForegroundGroup::Other).runs_shell());
        assert_eq!(
            grouped(script, TerminalPaneForegroundGroup::Pane).idle_shell(),
            Some("bash")
        );
        assert!(
            !grouped(
                pane(0, true, "vim", None),
                TerminalPaneForegroundGroup::Pane
            )
            .runs_shell()
        );
    }

    #[test]
    fn the_shell_reading_a_command_is_the_idle_one_else_the_sessions_default() {
        let posix =
            |command, default_shell| pane(0, true, command, default_shell).has_posix_shell();
        assert!(posix("-zsh", None));
        assert!(posix("dash", Some("/usr/bin/fish")));
        assert!(posix("cargo", Some("/bin/bash")));
        for other in [
            ("fish", None),
            ("-tcsh", Some("/bin/bash")),
            ("cargo", Some("/usr/bin/fish")),
            ("cargo", None),
            ("oil", Some("/usr/local/bin/oil")),
        ] {
            assert!(!posix(other.0, other.1), "{other:?}");
        }
        let script = grouped(
            pane(0, true, "fish", Some("/bin/sh")),
            TerminalPaneForegroundGroup::Other,
        );
        assert_eq!(script.shell_program(), Some("sh"));
    }

    #[test]
    fn a_session_is_idle_when_its_only_pane_waits_at_a_shell() {
        let session = |panes| TerminalSessionPanes {
            session_name: session("work"),
            attached_clients: 0,
            panes,
        };
        let idle = session(vec![pane(3, true, "zsh", None)]);
        assert_eq!(
            idle.sole_idle_shell_pane().map(|pane| pane.id.get()),
            Some(3)
        );
        for busy in [
            session(vec![pane(3, true, "claude", Some("/usr/bin/zsh"))]),
            session(vec![grouped(
                pane(3, true, "zsh", None),
                TerminalPaneForegroundGroup::Other,
            )]),
            session(vec![
                pane(3, true, "zsh", None),
                pane(4, false, "zsh", None),
            ]),
            session(Vec::new()),
        ] {
            assert_eq!(busy.sole_idle_shell_pane(), None, "{busy:?}");
        }
    }

    #[test]
    fn lookups_find_the_named_pane_or_the_one_the_session_shows() {
        let sessions = [
            TerminalSessionPanes {
                session_name: session("work"),
                attached_clients: 1,
                panes: vec![pane(3, false, "zsh", None), pane(4, true, "cargo", None)],
            },
            TerminalSessionPanes {
                session_name: session("other"),
                attached_clients: 0,
                panes: vec![pane(7, false, "zsh", None)],
            },
        ];
        let found = |name: &str, pane: Option<u32>| {
            find_session_pane(&sessions, &session(name), pane.map(TerminalPaneId::new))
                .map(|pane| pane.id.get())
        };
        assert_eq!(found("work", None), Ok(4));
        assert_eq!(found("work", Some(3)), Ok(3));
        assert_eq!(
            found("work", Some(7)),
            Err(TerminalPaneLookupError::PaneNotFound {
                session: session("work"),
                pane: TerminalPaneId::new(7)
            })
        );
        assert_eq!(
            found("missing", None),
            Err(TerminalPaneLookupError::SessionNotFound(session("missing")))
        );
        assert_eq!(
            found("other", None),
            Err(TerminalPaneLookupError::NoActivePane(session("other")))
        );
    }

    #[test]
    fn captures_read_from_one_line_up_to_the_bound() {
        assert_eq!(TerminalCaptureLineCount::try_new(1).unwrap().get(), 1);
        assert_eq!(
            TerminalCaptureLineCount::try_new(TERMINAL_CAPTURE_LINES_MAX.into())
                .unwrap()
                .get(),
            TERMINAL_CAPTURE_LINES_MAX
        );
        for invalid in [0, u32::from(TERMINAL_CAPTURE_LINES_MAX) + 1, u32::MAX] {
            assert!(
                TerminalCaptureLineCount::try_new(invalid).is_err(),
                "{invalid}"
            );
        }
    }
}
