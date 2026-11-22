//! Local shell tabs: the user's shell on a local pseudo-terminal, in the home directory, which a
//! window that offers them opens on request while its server does not answer. They run outside
//! the Mimux server, so the phone and the other windows never see them, and the desktop never
//! learns of them: they stay until the user closes them or their shell exits, whether or not the
//! server answers meanwhile. A tab whose terminal cannot start or fails stays, stopped with the
//! reason.

use std::{ffi::OsString, path::PathBuf};

use mimux_models::caller_session_environment::names_caller_session;

use super::{
    TabStop, WindowShell,
    tabs::{LOCAL_SHELLS_MAX, NativeTabId},
};
use crate::tab_terminal::{ProgramCommand, ProgramTerminalOptions, TabTerminal, TabTerminalEnd};

const SHELL_VARIABLE: &str = "SHELL";
/// The shell a user whose environment and account name none gets.
const SHELL_FALLBACK: &str = "/bin/sh";

/// What a local shell tab runs: the user's shell in their home directory, without the variables
/// of the window's environment that mark another session, such as the multiplexer pane or the
/// coding agent the window was launched from.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LocalShellProgram {
    shell: PathBuf,
    home: PathBuf,
    withheld: Vec<OsString>,
}

impl LocalShellProgram {
    /// Runs `shell` in `home`, leaving out the variables named in `inherited`, the window's
    /// environment, that mark another session.
    #[must_use]
    pub fn new(
        shell: PathBuf,
        home: PathBuf,
        inherited: impl IntoIterator<Item = OsString>,
    ) -> Self {
        Self {
            shell,
            home,
            withheld: inherited
                .into_iter()
                .filter(|name| names_caller_session(name))
                .collect(),
        }
    }

    /// The shell `SHELL` names, else the one the user's account names, in the home directory;
    /// `None` when the home directory is unknown.
    #[must_use]
    pub fn from_process() -> Option<Self> {
        let home = directories::BaseDirs::new()?.home_dir().to_path_buf();
        let shell = chosen_shell(
            std::env::var_os(SHELL_VARIABLE),
            mimux_native_service::account::login_shell,
        );
        Some(Self::new(
            shell,
            home,
            std::env::vars_os().map(|(name, _)| name),
        ))
    }

    #[must_use]
    pub fn command(&self) -> ProgramCommand {
        self.withheld.iter().fold(
            ProgramCommand::new(self.shell.clone().into(), Vec::new())
                .with_variable(SHELL_VARIABLE, &self.shell)
                .in_directory(self.home.clone()),
            ProgramCommand::without_variable,
        )
    }
}

/// The first absolute shell path of `variable` and the user's `account`, else
/// [`SHELL_FALLBACK`].
fn chosen_shell(variable: Option<OsString>, account: impl FnOnce() -> Option<OsString>) -> PathBuf {
    let absolute =
        |shell: Option<OsString>| shell.map(PathBuf::from).filter(|shell| shell.is_absolute());
    absolute(variable)
        .or_else(|| absolute(account()))
        .unwrap_or_else(|| PathBuf::from(SHELL_FALLBACK))
}

impl WindowShell {
    /// Whether the new-tab key and button open a local shell rather than asking the desktop for a
    /// session: in a window that offers local shells, while it cannot use its server.
    #[must_use]
    pub fn new_tab_opens_local_shell(&self) -> bool {
        self.launcher.local_shell.is_some() && self.server_lost()
    }

    /// Selects a new local shell tab after the others, which starts its shell, or the last one
    /// while [`LOCAL_SHELLS_MAX`] are open. Returns whether a local shell tab shows: a window
    /// without them opens none.
    pub fn open_local_shell(&mut self) -> bool {
        if self.closing || self.launcher.local_shell.is_none() {
            return false;
        }
        let id = match self.tabs.add_local_shell(self.retiring.len()) {
            Ok(Some(id)) => {
                self.start_local_shell(id);
                id
            }
            Ok(None) => {
                let Some(last) = self.tabs.local_shells().last().copied() else {
                    return false;
                };
                tracing::info!("{LOCAL_SHELLS_MAX} local shells are open, so the last one shows");
                last
            }
            Err(error) => {
                tracing::warn!(%error, "the local shell tab did not open");
                return false;
            }
        };
        self.select(id);
        true
    }

    /// Runs the user's shell for local shell tab `id`; a shell that cannot start leaves the tab
    /// stopped with the reason.
    fn start_local_shell(&mut self, id: NativeTabId) {
        let Some(program) = &self.launcher.local_shell else {
            return;
        };
        let command = program.command();
        let options = ProgramTerminalOptions {
            engine: self.launcher.engine,
            defaults: self.launcher.defaults.clone(),
            probe: None,
        };
        let started = TabTerminal::start_program(&self.launcher.runtime, &command, options)
            .map_err(|error| {
                let reason = format!("`{command}` did not start: {error}");
                tracing::warn!(%reason, "the local shell did not start");
                TabStop::LocalShellFailed(reason)
            });
        self.adopt_terminal(id, started);
    }

    /// Closes a stopped local shell tab and opens a new one in its stead.
    pub(super) fn reopen_local_shell(&mut self, id: NativeTabId) {
        if self.stop(id).is_some() {
            self.close(id);
            self.open_local_shell();
        }
    }

    /// The shell exiting, however it exited, closes its tab; a failed terminal keeps the tab,
    /// stopped with the reason.
    pub(super) fn local_shell_finished(&mut self, id: NativeTabId, end: &TabTerminalEnd) {
        let reason = match end {
            TabTerminalEnd::Closed => return,
            TabTerminalEnd::SessionEnded | TabTerminalEnd::ProgramFailed(_) => {
                self.close(id);
                return;
            }
            TabTerminalEnd::TerminalFailed(error) => format!("the terminal failed: {error}"),
            // Only server streams reject a terminal.
            TabTerminalEnd::Rejected(_) => "the terminal was refused".to_owned(),
        };
        if let Some(runtime) = self.terminals.get_mut(&id) {
            runtime.stop = Some(TabStop::LocalShellFailed(reason));
            self.after_selection();
        }
    }

    /// Whether the tab the window shows is a local shell tab.
    #[must_use]
    pub fn shows_local_shell(&self) -> bool {
        self.tabs
            .shown_in_row()
            .is_some_and(|id| self.tabs.is_local_shell(id))
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    #[test]
    fn the_shell_comes_from_shell_then_the_account_then_sh_and_must_be_absolute() {
        let account = || Some(OsString::from("/usr/bin/fish"));
        assert_eq!(
            chosen_shell(Some("/usr/bin/zsh".into()), account),
            Path::new("/usr/bin/zsh")
        );
        assert_eq!(chosen_shell(None, account), Path::new("/usr/bin/fish"));
        assert_eq!(
            chosen_shell(Some("zsh".into()), account),
            Path::new("/usr/bin/fish")
        );
        assert_eq!(
            chosen_shell(Some("".into()), || None),
            Path::new(SHELL_FALLBACK)
        );
    }

    #[test]
    fn the_shell_starts_at_home_naming_itself_without_another_sessions_markers() {
        let program = LocalShellProgram::new(
            PathBuf::from("/usr/bin/zsh"),
            PathBuf::from("/home/user"),
            ["PATH", "TMUX", "TMUX_PANE", "CLAUDECODE", "TMUX_TMPDIR"].map(OsString::from),
        );
        assert_eq!(
            program.withheld,
            ["TMUX", "TMUX_PANE", "CLAUDECODE"].map(OsString::from)
        );
        assert_eq!(program.command().to_string(), "/usr/bin/zsh");
    }
}
