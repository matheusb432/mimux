//! The Ask window's conversations, one per project and a plain one, each a Claude Code session in
//! a scratch session, and the shell line that starts one.

use std::{fmt, path::Path};

use thiserror::Error;

use crate::{
    ProjectId, ProjectMuxSessionName, ProjectName, ProjectPath, ScratchSessionBase,
    terminal::{TerminalCommandLine, TerminalCommandLineError, shell_word},
};

/// The plain conversation's scratch session name base and label, which begin a project's.
const ASK_NAME: &str = "ask";
/// The model a conversation runs when `[ask] model` names none.
pub const ASK_MODEL_DEFAULT: &str = "claude-sonnet-5-5";
const ASK_MODEL_BYTES_MAX: usize = 256;
/// The Claude Code launcher a conversation runs when `[ask] launcher` names none.
pub const ASK_LAUNCHER_DEFAULT: &str = "claude";
const ASK_LAUNCHER_BYTES_MAX: usize = 256;
/// Names a conversation's context pointer to `mimux ask context`, which Claude Code runs as its
/// `UserPromptSubmit` hook.
pub const ASK_CONTEXT_FILE_VARIABLE: &str = "MIMUX_ASK_CONTEXT_FILE";

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum AskConversation {
    /// The conversation summoned away from every project tab.
    Plain,
    /// A project's conversation, which mounts the project's directory.
    Project {
        id: ProjectId,
        mux_session_name: ProjectMuxSessionName,
        name: ProjectName,
        path: ProjectPath,
    },
}

impl AskConversation {
    /// The base of the conversation's scratch session names: `ask`, or `ask-<project session>`.
    #[must_use]
    pub fn scratch_session_base(&self) -> ScratchSessionBase {
        let project = match self {
            Self::Plain => None,
            Self::Project {
                mux_session_name, ..
            } => Some(mux_session_name),
        };
        ScratchSessionBase::from_fixed_name(ASK_NAME, project)
    }

    /// What the Ask window shows and Claude Code names the session: `ask`, or
    /// `ask · <project name>`.
    #[must_use]
    pub fn label(&self) -> String {
        match self {
            Self::Plain => ASK_NAME.to_owned(),
            Self::Project { name, .. } => format!("{ASK_NAME} · {name}"),
        }
    }
}

/// A model as `claude --model` takes it: 1 to 256 printable ASCII characters without spaces, not
/// starting with `-`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AskModel(String);

impl AskModel {
    pub fn try_new(name: String) -> Result<Self, AskModelError> {
        let is_model = !name.is_empty()
            && name.len() <= ASK_MODEL_BYTES_MAX
            && !name.starts_with('-')
            && name.bytes().all(|byte| byte.is_ascii_graphic());
        if !is_model {
            return Err(AskModelError);
        }
        Ok(Self(name))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Default for AskModel {
    fn default() -> Self {
        Self(ASK_MODEL_DEFAULT.to_owned())
    }
}

impl fmt::Display for AskModel {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Debug, Error, Eq, PartialEq)]
#[error(
    "a model is 1 to {ASK_MODEL_BYTES_MAX} printable ASCII characters without spaces, not starting \
     with `-`"
)]
pub struct AskModelError;

/// A program that starts Claude Code and passes its arguments on, such as `claude` or an account's
/// wrapper, named as the conversation's shell finds it on `PATH` or by path: 1 to 256 printable
/// ASCII characters without spaces or `=`, not starting with `-`, since `env` takes such words as
/// a variable or an option.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct AskLauncher(String);

impl AskLauncher {
    pub fn try_new(name: String) -> Result<Self, AskLauncherError> {
        let is_launcher = !name.is_empty()
            && name.len() <= ASK_LAUNCHER_BYTES_MAX
            && !name.starts_with('-')
            && name
                .bytes()
                .all(|byte| byte.is_ascii_graphic() && byte != b'=');
        if !is_launcher {
            return Err(AskLauncherError);
        }
        Ok(Self(name))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Default for AskLauncher {
    fn default() -> Self {
        Self(ASK_LAUNCHER_DEFAULT.to_owned())
    }
}

impl fmt::Display for AskLauncher {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Debug, Error, Eq, PartialEq)]
#[error(
    "a launcher is 1 to {ASK_LAUNCHER_BYTES_MAX} printable ASCII characters without spaces or \
     `=`, not starting with `-`"
)]
pub struct AskLauncherError;

/// An explicit `claude --permission-mode` argument. Even `default` overrides the account's mode.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AskPermissionMode {
    Default,
    Manual,
    AcceptEdits,
    Plan,
    Auto,
    DontAsk,
    BypassPermissions,
}

impl AskPermissionMode {
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        [
            Self::Default,
            Self::Manual,
            Self::AcceptEdits,
            Self::Plan,
            Self::Auto,
            Self::DontAsk,
            Self::BypassPermissions,
        ]
        .into_iter()
        .find(|mode| mode.as_str() == name)
    }

    const fn as_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Manual => "manual",
            Self::AcceptEdits => "acceptEdits",
            Self::Plan => "plan",
            Self::Auto => "auto",
            Self::DontAsk => "dontAsk",
            Self::BypassPermissions => "bypassPermissions",
        }
    }
}

/// What `[ask]` in Mimux's configuration sets for the next conversation.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AskSettings {
    pub launcher: AskLauncher,
    pub model: AskModel,
    pub permission_mode: Option<AskPermissionMode>,
}

/// The line typed into a new scratch session's shell to start a conversation. The leading space
/// lets shells omit it from history, `clear` wipes the echoed line before Claude Code paints,
/// and `exec` ends the session with the conversation. Without a permission override, the Claude
/// home selected by the launcher keeps its own mode.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AskLaunchCommand(TerminalCommandLine);

impl AskLaunchCommand {
    /// Builds the line for `conversation` with `settings`, whose hook reads the context pointer
    /// at the absolute `context_file`.
    ///
    /// # Errors
    ///
    /// Returns an error for a relative or non-UTF-8 context file, a non-UTF-8 project directory,
    /// and a line that is not one line within the pane input bound.
    pub fn try_new(
        conversation: &AskConversation,
        settings: &AskSettings,
        context_file: &Path,
    ) -> Result<Self, AskLaunchCommandError> {
        if !context_file.is_absolute() {
            return Err(AskLaunchCommandError::ContextFileRelative);
        }
        let context_file = context_file
            .to_str()
            .ok_or(AskLaunchCommandError::ContextFileNotUtf8)?;
        let mut line = format!(
            " clear; exec env {ASK_CONTEXT_FILE_VARIABLE}={} {}",
            shell_word(context_file),
            shell_word(settings.launcher.as_str()),
        );
        if let Some(mode) = settings.permission_mode {
            line.push_str(" --permission-mode ");
            line.push_str(mode.as_str());
        }
        line.push_str(" --model ");
        line.push_str(&shell_word(settings.model.as_str()));
        line.push_str(" --name ");
        line.push_str(&shell_word(&conversation.label()));
        if let AskConversation::Project { path, .. } = conversation {
            let path = path
                .as_path()
                .to_str()
                .ok_or(AskLaunchCommandError::ProjectPathNotUtf8)?;
            line.push_str(" --add-dir ");
            line.push_str(&shell_word(path));
        }
        Ok(Self(TerminalCommandLine::try_new(line)?))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        self.0.as_ref()
    }

    #[must_use]
    pub fn into_command_line(self) -> TerminalCommandLine {
        self.0
    }
}

#[derive(Debug, Error, Eq, PartialEq)]
pub enum AskLaunchCommandError {
    #[error("the Ask context file path is not absolute")]
    ContextFileRelative,
    #[error("the Ask context file path is not UTF-8")]
    ContextFileNotUtf8,
    #[error("the project's directory is not UTF-8")]
    ProjectPathNotUtf8,
    #[error("the Ask launch command is not one shell line: {0}")]
    CommandLine(#[from] TerminalCommandLineError),
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::{SessionName, terminal::TERMINAL_COMMAND_LINE_BYTES_MAX};

    const CONTEXT_FILE: &str = "/home/ana/.config/mimux/gui/7681/ask/ask-mimux.json";

    fn project(name: &str, path: &str) -> AskConversation {
        AskConversation::Project {
            id: ProjectId::try_new("MUX".to_owned()).unwrap(),
            mux_session_name: ProjectMuxSessionName::try_new("mimux".to_owned()).unwrap(),
            name: ProjectName::try_new(name.to_owned()).unwrap(),
            path: ProjectPath::try_new(PathBuf::from(path)).unwrap(),
        }
    }

    fn launch(conversation: &AskConversation) -> Result<String, AskLaunchCommandError> {
        AskLaunchCommand::try_new(
            conversation,
            &AskSettings::default(),
            Path::new(CONTEXT_FILE),
        )
        .map(|command| command.as_str().to_owned())
    }

    #[test]
    fn conversations_run_in_ask_families_under_their_label() {
        let plain = AskConversation::Plain;
        let mimux = project("Mimux", "/src/mimux");
        for (conversation, base, label) in
            [(&plain, "ask", "ask"), (&mimux, "ask-mimux", "ask · Mimux")]
        {
            let scratch = conversation.scratch_session_base();
            assert_eq!(scratch.to_string(), base);
            assert!(
                ScratchSessionBase::try_new(SessionName::try_new(base.to_owned()).unwrap()).is_ok()
            );
            assert_eq!(conversation.label(), label);
        }
    }

    #[test]
    fn the_plain_conversation_mounts_nothing_and_inherits_claude_permissions() {
        assert_eq!(
            launch(&AskConversation::Plain).unwrap(),
            format!(
                " clear; exec env MIMUX_ASK_CONTEXT_FILE={CONTEXT_FILE} claude \
                 --model claude-sonnet-5-5 --name ask"
            )
        );
    }

    #[test]
    fn a_configured_permission_mode_overrides_claude_settings_even_for_default() {
        for name in [
            "default",
            "manual",
            "acceptEdits",
            "plan",
            "auto",
            "dontAsk",
            "bypassPermissions",
        ] {
            let settings = AskSettings {
                permission_mode: AskPermissionMode::from_name(name),
                ..AskSettings::default()
            };
            let command = AskLaunchCommand::try_new(
                &AskConversation::Plain,
                &settings,
                Path::new(CONTEXT_FILE),
            )
            .unwrap();
            assert_eq!(
                command.as_str(),
                format!(
                    " clear; exec env MIMUX_ASK_CONTEXT_FILE={CONTEXT_FILE} claude \
                     --permission-mode {name} --model claude-sonnet-5-5 --name ask"
                )
            );
        }
    }

    #[test]
    fn a_project_conversation_mounts_its_directory_and_quotes_words_the_shell_would_split() {
        let settings = AskSettings {
            launcher: AskLauncher::try_new("claude-[ana]".to_owned()).unwrap(),
            model: AskModel::try_new("claude-opus-5-5[1m]".to_owned()).unwrap(),
            permission_mode: Some(AskPermissionMode::BypassPermissions),
        };
        let command = AskLaunchCommand::try_new(
            &project("Ana's notes", "/home/ana/my notes"),
            &settings,
            Path::new("/home/ana/.config/mimux/gui/7681/ask/ask-mimux.json"),
        )
        .unwrap();
        assert_eq!(
            command.as_str(),
            r" clear; exec env MIMUX_ASK_CONTEXT_FILE=/home/ana/.config/mimux/gui/7681/ask/ask-mimux.json 'claude-[ana]' --permission-mode bypassPermissions --model 'claude-opus-5-5[1m]' --name 'ask · Ana'\''s notes' --add-dir '/home/ana/my notes'"
        );
    }

    #[test]
    fn a_line_past_the_pane_input_bound_or_over_two_lines_is_refused() {
        let deep = format!("/{}", "d".repeat(TERMINAL_COMMAND_LINE_BYTES_MAX));
        assert_eq!(
            launch(&project("Mimux", &deep)),
            Err(AskLaunchCommandError::CommandLine(
                TerminalCommandLineError::TooLong
            ))
        );
        assert_eq!(
            launch(&project("Mi\nmux", "/src/mimux")),
            Err(AskLaunchCommandError::CommandLine(
                TerminalCommandLineError::ControlCharacter
            ))
        );
        assert_eq!(
            AskLaunchCommand::try_new(
                &AskConversation::Plain,
                &AskSettings::default(),
                Path::new("ask/ask.json"),
            ),
            Err(AskLaunchCommandError::ContextFileRelative)
        );
    }

    #[test]
    fn models_are_one_word_that_is_not_a_flag() {
        for model in ["claude-sonnet-5-5", "opus", "claude-opus-5-5[1m]"] {
            assert!(AskModel::try_new(model.to_owned()).is_ok(), "{model}");
        }
        for model in ["", "-p", "two words", "tab\tmodel", "é"] {
            assert_eq!(
                AskModel::try_new(model.to_owned()),
                Err(AskModelError),
                "{model:?}"
            );
        }
        assert!(AskModel::try_new("m".repeat(ASK_MODEL_BYTES_MAX + 1)).is_err());
    }

    #[test]
    fn launchers_are_one_word_that_env_runs_as_a_program() {
        for launcher in ["claude", "claude-alt", "/home/ana/.local/bin/claude-wrk"] {
            assert!(
                AskLauncher::try_new(launcher.to_owned()).is_ok(),
                "{launcher}"
            );
        }
        for launcher in ["", "-u", "HOME=/tmp", "two words", "é"] {
            assert_eq!(
                AskLauncher::try_new(launcher.to_owned()),
                Err(AskLauncherError),
                "{launcher:?}"
            );
        }
        assert!(AskLauncher::try_new("l".repeat(ASK_LAUNCHER_BYTES_MAX + 1)).is_err());
    }
}
