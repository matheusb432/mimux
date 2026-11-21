//! `pwf session`, which claims pwf tasks and starts an agent on them inline, and the agent
//! choices it shares with starting an agent directly.

mod options;

use std::{fmt, str::FromStr};

pub use mimux_replica_models::SESSION_TASKS_MAX;
pub use options::{
    TaskSessionAgent, TaskSessionDefaults, TaskSessionModelEffort, TaskSessionOptions,
    TaskSessionSnippet,
};
use thiserror::Error;

use crate::{
    ProjectId,
    agents::{AgentHarness, AgentTaskId, AgentTaskIds},
    terminal::shell_words,
};

const AGENT_ACCOUNT_NAME_CHARS_MAX: usize = 32;
const TASK_SESSION_SNIPPET_ID_CHARS_MAX: usize = 64;

/// The words that start every `pwf session` command line, before its tasks.
pub const TASK_SESSION_COMMAND_WORDS: [&str; 2] = ["pwf", "session"];

/// The `pwf session` command line: `pwf session IDS`, then its choices' words.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TaskSession {
    pub tasks: TaskSessionTasks,
    pub choices: TaskSessionChoices,
}

/// What a `pwf session` command sets beyond its tasks; an absent choice leaves pwf's session
/// settings.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TaskSessionChoices {
    pub agent: Option<AgentChoice>,
    /// pwf's context snippets, which it appends in this order.
    pub snippets: Vec<TaskSessionSnippetId>,
    pub prompt: Option<AgentPrompt>,
    pub model: Option<AgentModelName>,
    pub effort: Option<TaskSessionEffort>,
}

impl TaskSession {
    /// The command's words, unquoted.
    #[must_use]
    pub fn words(&self) -> Vec<String> {
        let tasks = self
            .tasks
            .ids()
            .iter()
            .map(AsRef::as_ref)
            .collect::<Vec<&str>>()
            .join(",");
        TASK_SESSION_COMMAND_WORDS
            .iter()
            .map(|word| (*word).to_owned())
            .chain([tasks])
            .chain(self.choices.words_after_tasks())
            .collect()
    }

    /// The command as one POSIX shell line, each word quoted by [`shell_words`].
    #[must_use]
    pub fn shell_line(&self) -> String {
        shell_words(&self.words())
    }
}

impl TaskSessionChoices {
    /// The words that follow the tasks, unquoted: `-y`, which skips pwf's confirmation since the
    /// caller confirmed, then `-a`, `-w`, `-p`, `-m`, and `-e` for the choices made.
    #[must_use]
    pub fn words_after_tasks(&self) -> Vec<String> {
        let mut words = vec!["-y".to_owned()];
        if let Some(agent) = &self.agent {
            words.extend(["-a".to_owned(), agent.to_string()]);
        }
        if !self.snippets.is_empty() {
            let snippets = self
                .snippets
                .iter()
                .map(TaskSessionSnippetId::as_str)
                .collect::<Vec<_>>()
                .join(",");
            words.push(format!("-w:{snippets}"));
        }
        if let Some(prompt) = &self.prompt {
            // pwf's parser would read a separate value that starts with `-` as a flag.
            if prompt.as_str().starts_with('-') {
                words.push(format!("--push-prompt={}", prompt.as_str()));
            } else {
                words.extend(["-p".to_owned(), prompt.as_str().to_owned()]);
            }
        }
        if let Some(model) = &self.model {
            words.extend(["-m".to_owned(), model.as_str().to_owned()]);
        }
        if let Some(effort) = self.effort {
            words.extend(["-e".to_owned(), effort.as_str().to_owned()]);
        }
        words
    }
}

/// The tasks one session claims: one to [`SESSION_TASKS_MAX`] distinct task IDs of one pwf
/// project, in the order given. [`AgentTaskIds`] holds them, so its bound is pwf's.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TaskSessionTasks {
    ids: AgentTaskIds,
    project_code: ProjectId,
}

impl TaskSessionTasks {
    /// Takes the IDs when each starts with a pwf project code and all start with the same one.
    ///
    /// # Errors
    ///
    /// Returns an error for no IDs, an ID without a project code, and IDs of several projects.
    pub fn try_new(ids: AgentTaskIds) -> Result<Self, TaskSessionTasksError> {
        let mut codes = ids.as_slice().iter().map(|id| {
            task_project_code(id).ok_or_else(|| TaskSessionTasksError::NoProjectCode(id.clone()))
        });
        let project_code = codes.next().ok_or(TaskSessionTasksError::Empty)??;
        for code in codes {
            if code? != project_code {
                return Err(TaskSessionTasksError::SeveralProjects);
            }
        }
        Ok(Self { ids, project_code })
    }

    #[must_use]
    pub fn ids(&self) -> &[AgentTaskId] {
        self.ids.as_slice()
    }

    /// The tasks' pwf project code, such as `MUX` for `MUX-0367` or `mux367`. pwf codes follow
    /// mimux's project ID rules, and the user's mimux projects take their pwf project's code as
    /// their ID.
    #[must_use]
    pub const fn project_code(&self) -> &ProjectId {
        &self.project_code
    }
}

/// The task's pwf project code: the code before its ID's dash, such as `MUX` in `MUX-0367`, or
/// the letters before the number of a short ID such as `mux367`. `None` when that text is no
/// project code. The mimux project of that ID, when one exists, is the task's project.
#[must_use]
pub fn task_project_code(id: &AgentTaskId) -> Option<ProjectId> {
    let id = id.as_ref();
    let code = match id.split_once('-') {
        Some((code, _)) => code,
        None => id.trim_end_matches(|character: char| character.is_ascii_digit()),
    };
    ProjectId::try_new(code.to_owned()).ok()
}

#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum TaskSessionTasksError {
    #[error("a task session takes at least one task")]
    Empty,
    #[error("task {0} names no pwf project code, such as MUX in MUX-0367")]
    NoProjectCode(AgentTaskId),
    #[error("the tasks belong to several pwf projects, and a session takes one project's tasks")]
    SeveralProjects,
}

/// An agent, optionally through one of its accounts, written `claude` or `claude:alt` as pwf
/// takes it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentChoice {
    pub harness: AgentHarness,
    pub account: Option<AgentAccountName>,
}

impl fmt::Display for AgentChoice {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.harness.command())?;
        match &self.account {
            Some(account) => write!(formatter, ":{account}"),
            None => Ok(()),
        }
    }
}

impl FromStr for AgentChoice {
    type Err = AgentChoiceError;

    /// Reads what [`fmt::Display`] writes, such as `claude` or `claude:alt`.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let (command, account) = match text.split_once(':') {
            Some((command, account)) => (command, Some(account)),
            None => (text, None),
        };
        let harness = AgentHarness::ALL
            .into_iter()
            .find(|harness| harness.command() == command)
            .ok_or(AgentChoiceError)?;
        let account = account
            .map(|account| AgentAccountName::try_new(account.to_owned()))
            .transpose()
            .map_err(|_| AgentChoiceError)?;
        Ok(Self { harness, account })
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
#[error("agents are claude or codex, optionally followed by ':' and an account name")]
pub struct AgentChoiceError;

/// An account name as pwf and mimux configure them: 1 to 32 ASCII letters, digits, `-`, and
/// `_`, starting with a letter or digit.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct AgentAccountName(String);

impl AgentAccountName {
    /// # Errors
    ///
    /// Returns an error for a name outside the account name rules.
    pub fn try_new(name: String) -> Result<Self, AgentAccountNameError> {
        let is_name = name.len() <= AGENT_ACCOUNT_NAME_CHARS_MAX
            && name.starts_with(|first: char| first.is_ascii_alphanumeric())
            && name.chars().all(|character| {
                character.is_ascii_alphanumeric() || matches!(character, '-' | '_')
            });
        if is_name {
            Ok(Self(name))
        } else {
            Err(AgentAccountNameError)
        }
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for AgentAccountName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
#[error(
    "account names are 1 to {AGENT_ACCOUNT_NAME_CHARS_MAX} ASCII letters, digits, '-', and '_', \
     starting with a letter or digit"
)]
pub struct AgentAccountNameError;

/// An agent's first prompt: text on one line without control characters, which a typed command
/// line can carry.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentPrompt(String);

impl AgentPrompt {
    /// # Errors
    ///
    /// Returns an error for blank text and text with a control character, such as a newline.
    pub fn try_new(text: String) -> Result<Self, AgentPromptError> {
        if is_one_line(&text) {
            Ok(Self(text))
        } else {
            Err(AgentPromptError)
        }
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
#[error("prompt is text on one line, without tabs or other control characters")]
pub struct AgentPromptError;

/// A model an agent runs, as its model flag takes it: text on one line without control
/// characters that does not start with `-`, which the agent would read as a flag.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentModelName(String);

impl AgentModelName {
    /// # Errors
    ///
    /// Returns an error for a name starting with `-`, blank text, and text with a control
    /// character.
    pub fn try_new(name: String) -> Result<Self, AgentModelNameError> {
        if name.starts_with('-') {
            return Err(AgentModelNameError::LeadingDash);
        }
        if !is_one_line(&name) {
            return Err(AgentModelNameError::NotOneLine);
        }
        Ok(Self(name))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum AgentModelNameError {
    #[error("model is a model name, which does not start with '-'")]
    LeadingDash,
    #[error("model is text on one line, without tabs or other control characters")]
    NotOneLine,
}

fn is_one_line(text: &str) -> bool {
    !text.trim().is_empty() && !text.chars().any(char::is_control)
}

/// A pwf context snippet's ID, such as `w` or `g`: 1 to 64 ASCII letters, digits, `-`, or `_`,
/// as pwf names them.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct TaskSessionSnippetId(String);

impl TaskSessionSnippetId {
    /// # Errors
    ///
    /// Returns an error for an ID outside pwf's snippet ID rules.
    pub fn try_new(id: String) -> Result<Self, TaskSessionSnippetIdError> {
        let is_id = !id.is_empty()
            && id.len() <= TASK_SESSION_SNIPPET_ID_CHARS_MAX
            && id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'));
        if is_id {
            Ok(Self(id))
        } else {
            Err(TaskSessionSnippetIdError)
        }
    }

    /// pwf's built-in `w`, which starts the agent in the session's Git worktree.
    #[must_use]
    pub fn worktree() -> Self {
        Self("w".to_owned())
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
#[error(
    "snippet IDs are 1 to {TASK_SESSION_SNIPPET_ID_CHARS_MAX} ASCII letters, digits, '-', or '_'"
)]
pub struct TaskSessionSnippetIdError;

/// The reasoning effort `pwf session -e` takes.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum TaskSessionEffort {
    Low,
    Medium,
    High,
    Xhigh,
    Max,
}

impl TaskSessionEffort {
    /// From least to most effort.
    pub const ALL: [Self; 5] = [Self::Low, Self::Medium, Self::High, Self::Xhigh, Self::Max];

    /// How pwf spells it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Xhigh => "xhigh",
            Self::Max => "max",
        }
    }
}

impl FromStr for TaskSessionEffort {
    type Err = TaskSessionEffortError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|effort| effort.as_str() == text)
            .ok_or(TaskSessionEffortError)
    }
}

impl fmt::Display for TaskSessionEffort {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
#[error(
    "effort is one of {}",
    TaskSessionEffort::ALL.map(TaskSessionEffort::as_str).join(", ")
)]
pub struct TaskSessionEffortError;

#[cfg(test)]
mod tests {
    use super::*;

    fn tasks(ids: &[&str]) -> Result<TaskSessionTasks, TaskSessionTasksError> {
        let ids = ids
            .iter()
            .map(|id| AgentTaskId::try_new((*id).to_owned()).unwrap())
            .collect();
        TaskSessionTasks::try_new(AgentTaskIds::try_new(ids).unwrap())
    }

    /// A session of `ids` with pwf's session settings for everything else.
    fn session(ids: &[&str]) -> TaskSession {
        TaskSession {
            tasks: tasks(ids).unwrap(),
            choices: TaskSessionChoices::default(),
        }
    }

    fn snippets(ids: &[&str]) -> Vec<TaskSessionSnippetId> {
        ids.iter()
            .map(|id| TaskSessionSnippetId::try_new((*id).to_owned()).unwrap())
            .collect()
    }

    fn agent(harness: AgentHarness, account: Option<&str>) -> AgentChoice {
        AgentChoice {
            harness,
            account: account.map(|account| AgentAccountName::try_new(account.to_owned()).unwrap()),
        }
    }

    fn prompt(text: &str) -> AgentPrompt {
        AgentPrompt::try_new(text.to_owned()).unwrap()
    }

    #[test]
    fn a_session_sets_only_the_flags_its_options_give() {
        assert_eq!(
            session(&["MUX-0367"]).shell_line(),
            "pwf session MUX-0367 -y"
        );
        assert_eq!(
            TaskSession {
                choices: TaskSessionChoices {
                    agent: Some(agent(AgentHarness::ClaudeCode, None)),
                    ..TaskSessionChoices::default()
                },
                ..session(&["MUX-0367"])
            }
            .shell_line(),
            "pwf session MUX-0367 -y -a claude"
        );
        assert_eq!(
            TaskSession {
                choices: TaskSessionChoices {
                    snippets: snippets(&["w"]),
                    ..TaskSessionChoices::default()
                },
                ..session(&["MUX-0367"])
            }
            .shell_line(),
            "pwf session MUX-0367 -y -w:w"
        );
        assert_eq!(
            TaskSession {
                choices: TaskSessionChoices {
                    effort: Some(TaskSessionEffort::Max),
                    ..TaskSessionChoices::default()
                },
                ..session(&["MUX-0367"])
            }
            .shell_line(),
            "pwf session MUX-0367 -y -e max"
        );
        assert_eq!(
            TaskSession {
                choices: TaskSessionChoices {
                    agent: Some(agent(AgentHarness::Codex, Some("work"))),
                    snippets: snippets(&["w", "g", "sub"]),
                    prompt: Some(prompt("Start with the tests")),
                    model: Some(AgentModelName::try_new("gpt-5.1".to_owned()).unwrap()),
                    effort: Some(TaskSessionEffort::Xhigh),
                },
                ..session(&["MUX-0367", "MUX-0368"])
            }
            .words(),
            [
                "pwf",
                "session",
                "MUX-0367,MUX-0368",
                "-y",
                "-a",
                "codex:work",
                "-w:w,g,sub",
                "-p",
                "Start with the tests",
                "-m",
                "gpt-5.1",
                "-e",
                "xhigh",
            ]
        );
    }

    #[test]
    fn prompts_are_quoted_for_the_shell_and_pushed_whole_when_they_start_with_a_dash() {
        assert_eq!(
            TaskSession {
                choices: TaskSessionChoices {
                    prompt: Some(prompt("Start with the tests; don't push $HOME")),
                    ..TaskSessionChoices::default()
                },
                ..session(&["MUX-0367"])
            }
            .shell_line(),
            r"pwf session MUX-0367 -y -p 'Start with the tests; don'\''t push $HOME'"
        );
        assert_eq!(
            TaskSession {
                choices: TaskSessionChoices {
                    prompt: Some(prompt("-v first")),
                    ..TaskSessionChoices::default()
                },
                ..session(&["MUX-1"])
            }
            .shell_line(),
            "pwf session MUX-1 -y '--push-prompt=-v first'"
        );
    }

    #[test]
    fn tasks_of_one_project_keep_their_order_and_name_its_code() {
        let mixed_forms = tasks(&["mux367", "MUX-0368", "mux-12"]).unwrap();

        assert_eq!(mixed_forms.project_code().as_ref(), "MUX");
        assert_eq!(
            mixed_forms
                .ids()
                .iter()
                .map(AsRef::as_ref)
                .collect::<Vec<&str>>(),
            ["mux367", "MUX-0368", "mux-12"]
        );
        assert_eq!(tasks(&["pwf12"]).unwrap().project_code().as_ref(), "PWF");
    }

    #[test]
    fn tasks_without_one_shared_project_code_are_refused() {
        let id = |raw: &str| AgentTaskId::try_new(raw.to_owned()).unwrap();

        assert_eq!(
            tasks(&["MUX-1", "PWF-2"]),
            Err(TaskSessionTasksError::SeveralProjects)
        );
        assert_eq!(
            tasks(&["MUX-1", "12"]),
            Err(TaskSessionTasksError::NoProjectCode(id("12")))
        );
        for no_code in ["12", "LONGER-1", "-y", "M-1"] {
            assert_eq!(
                tasks(&[no_code]),
                Err(TaskSessionTasksError::NoProjectCode(id(no_code)))
            );
        }
        assert_eq!(tasks(&[]), Err(TaskSessionTasksError::Empty));
    }

    #[test]
    fn a_session_takes_up_to_pwfs_task_limit() {
        let ids = |count: usize| {
            (1..=count)
                .map(|number| AgentTaskId::try_new(format!("MUX-{number}")).unwrap())
                .collect::<Vec<_>>()
        };

        let most = AgentTaskIds::try_new(ids(SESSION_TASKS_MAX)).unwrap();
        assert_eq!(
            TaskSessionTasks::try_new(most).unwrap().ids().len(),
            SESSION_TASKS_MAX
        );
        assert_eq!(
            AgentTaskIds::try_new(ids(SESSION_TASKS_MAX + 1)),
            Err(crate::agents::AgentTaskIdsError::TooMany)
        );
    }

    #[test]
    fn option_values_refuse_what_the_command_line_cannot_carry() {
        assert!(AgentAccountName::try_new("claude-alt_2".to_owned()).is_ok());
        for account in ["", "-alt", "a b", "a:b", &"a".repeat(33)] {
            assert!(
                AgentAccountName::try_new(account.to_owned()).is_err(),
                "{account:?}"
            );
        }
        for snippet in ["w", "sub", "my-snippet_2"] {
            assert!(TaskSessionSnippetId::try_new(snippet.to_owned()).is_ok());
        }
        for snippet in ["", "a,b", "a b", &"s".repeat(65)] {
            assert!(
                TaskSessionSnippetId::try_new(snippet.to_owned()).is_err(),
                "{snippet:?}"
            );
        }
        for blank_or_lines in ["", "  ", "two\nlines", "a\tb"] {
            assert_eq!(
                AgentPrompt::try_new(blank_or_lines.to_owned()),
                Err(AgentPromptError)
            );
        }
        assert_eq!(
            AgentModelName::try_new("--dangerously-skip-permissions".to_owned()),
            Err(AgentModelNameError::LeadingDash)
        );
        assert_eq!(
            AgentModelName::try_new("opus\n".to_owned()),
            Err(AgentModelNameError::NotOneLine)
        );
    }

    #[test]
    fn agents_read_back_as_pwf_spells_them() {
        for choice in [
            agent(AgentHarness::ClaudeCode, None),
            agent(AgentHarness::Codex, Some("work")),
        ] {
            assert_eq!(choice.to_string().parse(), Ok(choice));
        }
        for invalid in ["", "gemini", "claude:", "claude:a b", "Claude"] {
            assert_eq!(
                invalid.parse::<AgentChoice>(),
                Err(AgentChoiceError),
                "{invalid:?}"
            );
        }
    }

    #[test]
    fn efforts_read_back_as_pwf_spells_them() {
        for effort in TaskSessionEffort::ALL {
            assert_eq!(effort.as_str().parse(), Ok(effort));
        }
        assert_eq!(
            "huge".parse::<TaskSessionEffort>().unwrap_err().to_string(),
            "effort is one of low, medium, high, xhigh, max"
        );
    }
}
