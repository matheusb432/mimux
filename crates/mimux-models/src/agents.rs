//! Claude Code agents running in this machine's tmux panes, as their hooks report them.

mod answer;
mod overview;
mod registry;

use std::fmt;

pub use answer::{AgentAnswer, AgentAnswerError, AgentInput, AgentInputTarget};
pub use overview::{AgentAnswerChoices, AgentElapsed, AgentKey, AgentsOverview, HostedAgent};
pub use registry::{AgentPaneObservation, AgentRegistry, AgentReportOutcome};
use thiserror::Error;

use crate::{
    RemoteHost, SessionName,
    terminal_activity::{TerminalNotification, TerminalPaneId},
    text::printable_text,
};

/// Bounds the agents one machine reports.
pub const AGENTS_MAX: usize = 64;
pub const AGENT_TASKS_MAX: usize = 8;
pub const AGENT_QUESTIONS_MAX: usize = 4;
/// A digit key chooses an option, so a question offers at most nine.
pub const AGENT_QUESTION_OPTIONS_MAX: usize = 9;
const AGENT_IDENTIFIER_BYTES_MAX: usize = 128;
const AGENT_TASK_ID_BYTES_MAX: usize = 32;
const AGENT_TOOL_NAME_CHARS_MAX: usize = 64;
const AGENT_TEXT_CHARS_MAX: usize = 256;

fn is_identifier(value: &str, bytes_max: usize) -> bool {
    !value.is_empty()
        && value.len() <= bytes_max
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

/// A Claude Code conversation, its hooks' `session_id`.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct AgentConversationId(String);

impl AgentConversationId {
    pub fn try_new(value: String) -> Result<Self, AgentConversationIdError> {
        if is_identifier(&value, AGENT_IDENTIFIER_BYTES_MAX) {
            Ok(Self(value))
        } else {
            Err(AgentConversationIdError)
        }
    }
}

impl AsRef<str> for AgentConversationId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for AgentConversationId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
#[error("agent conversation IDs are 1 to 128 ASCII letters, digits, hyphens, or underscores")]
pub struct AgentConversationIdError;

/// One tool call, its hooks' `tool_use_id`, which pairs a call's start with its end.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct AgentToolUseId(String);

impl AgentToolUseId {
    pub fn try_new(value: String) -> Result<Self, AgentToolUseIdError> {
        if is_identifier(&value, AGENT_IDENTIFIER_BYTES_MAX) {
            Ok(Self(value))
        } else {
            Err(AgentToolUseIdError)
        }
    }
}

impl AsRef<str> for AgentToolUseId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
#[error("tool use IDs are 1 to 128 ASCII letters, digits, hyphens, or underscores")]
pub struct AgentToolUseIdError;

/// A pwf task ID such as `MUX-0290`.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct AgentTaskId(String);

impl AgentTaskId {
    pub fn try_new(value: String) -> Result<Self, AgentTaskIdError> {
        if is_identifier(&value, AGENT_TASK_ID_BYTES_MAX) {
            Ok(Self(value))
        } else {
            Err(AgentTaskIdError)
        }
    }
}

impl AsRef<str> for AgentTaskId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for AgentTaskId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
#[error("task IDs are 1 to 32 ASCII letters, digits, hyphens, or underscores")]
pub struct AgentTaskIdError;

/// The distinct tasks an agent works on, in the order its session named them.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AgentTaskIds(Vec<AgentTaskId>);

impl AgentTaskIds {
    pub fn try_new(ids: Vec<AgentTaskId>) -> Result<Self, AgentTaskIdsError> {
        if ids.len() > AGENT_TASKS_MAX {
            return Err(AgentTaskIdsError::TooMany);
        }
        if ids
            .iter()
            .enumerate()
            .any(|(index, id)| ids[..index].contains(id))
        {
            return Err(AgentTaskIdsError::Repeated);
        }
        Ok(Self(ids))
    }

    #[must_use]
    pub fn as_slice(&self) -> &[AgentTaskId] {
        &self.0
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum AgentTaskIdsError {
    #[error("an agent links at most {AGENT_TASKS_MAX} tasks")]
    TooMany,
    #[error("an agent links each task once")]
    Repeated,
}

macro_rules! bounded_text {
    ($(#[$meta:meta])* $name:ident, $error:ident, $chars_max:expr, $message:literal) => {
        $(#[$meta])*
        #[derive(Clone, Debug, Eq, Hash, PartialEq)]
        pub struct $name(String);

        impl $name {
            /// Returns `None` when the text has nothing printable.
            #[must_use]
            pub fn from_text(raw: &str) -> Option<Self> {
                printable_text(raw, $chars_max).map(Self)
            }

            /// Accepts only text that [`Self::from_text`] would keep unchanged.
            pub fn try_new(value: String) -> Result<Self, $error> {
                match Self::from_text(&value) {
                    Some(text) if text.0 == value => Ok(text),
                    _ => Err($error),
                }
            }
        }

        impl AsRef<str> for $name {
            fn as_ref(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str(&self.0)
            }
        }

        #[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
        #[error($message)]
        pub struct $error;
    };
}

bounded_text!(
    /// Bounded printable text an agent reported, such as a command, question, or error message.
    AgentText,
    AgentTextError,
    AGENT_TEXT_CHARS_MAX,
    "agent text is empty, unprintable, or too long"
);

bounded_text!(
    /// A Claude Code tool name such as `Bash` or `mcp__pwf__task_get`.
    AgentToolName,
    AgentToolNameError,
    AGENT_TOOL_NAME_CHARS_MAX,
    "tool names are empty, unprintable, or too long"
);

/// A tool call: its tool and a one-line summary such as its command, path, or URL.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentStep {
    pub tool: AgentToolName,
    pub summary: Option<AgentText>,
}

/// One question of an `AskUserQuestion` call.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentQuestion {
    header: Option<AgentText>,
    text: AgentText,
    multi_select: bool,
    options: Vec<AgentText>,
}

impl AgentQuestion {
    pub fn try_new(
        header: Option<AgentText>,
        text: AgentText,
        multi_select: bool,
        options: Vec<AgentText>,
    ) -> Result<Self, AgentQuestionError> {
        if options.is_empty() || options.len() > AGENT_QUESTION_OPTIONS_MAX {
            return Err(AgentQuestionError::OptionCount);
        }
        Ok(Self {
            header,
            text,
            multi_select,
            options,
        })
    }

    #[must_use]
    pub const fn header(&self) -> Option<&AgentText> {
        self.header.as_ref()
    }

    #[must_use]
    pub const fn text(&self) -> &AgentText {
        &self.text
    }

    #[must_use]
    pub const fn multi_select(&self) -> bool {
        self.multi_select
    }

    #[must_use]
    pub fn options(&self) -> &[AgentText] {
        &self.options
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum AgentQuestionError {
    #[error("a question offers 1 to {AGENT_QUESTION_OPTIONS_MAX} options")]
    OptionCount,
    #[error("a question call asks 1 to {AGENT_QUESTIONS_MAX} questions")]
    QuestionCount,
}

/// The questions of one `AskUserQuestion` call.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentQuestions(Vec<AgentQuestion>);

impl AgentQuestions {
    pub fn try_new(questions: Vec<AgentQuestion>) -> Result<Self, AgentQuestionError> {
        if questions.is_empty() || questions.len() > AGENT_QUESTIONS_MAX {
            return Err(AgentQuestionError::QuestionCount);
        }
        Ok(Self(questions))
    }

    #[must_use]
    pub fn as_slice(&self) -> &[AgentQuestion] {
        &self.0
    }

    /// The only question when one option answers the whole call.
    #[must_use]
    pub fn single_choice(&self) -> Option<&AgentQuestion> {
        match self.0.as_slice() {
            [question] if !question.multi_select => Some(question),
            _ => None,
        }
    }
}

/// What a waiting agent asks of its owner.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AgentPending {
    Permission(AgentStep),
    Questions(AgentQuestions),
    /// Claude needs input it describes only by this message.
    Input(AgentText),
}

/// How a turn failed: Claude Code's error kind, such as `rate_limit`, and its last message.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentFailure {
    pub kind: AgentText,
    pub message: Option<AgentText>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AgentActivity {
    Working,
    Waiting(AgentPending),
    Done,
    Errored(AgentFailure),
}

impl AgentActivity {
    /// Whether the agent waits on its owner, who answers a waiting agent or retries a failed turn.
    #[must_use]
    pub const fn needs_owner(&self) -> bool {
        matches!(self, Self::Waiting(_) | Self::Errored(_))
    }

    /// What a notification says while the agent needs its owner.
    #[must_use]
    pub fn owner_notice(&self) -> Option<TerminalNotification> {
        match self {
            Self::Working | Self::Done => None,
            Self::Waiting(AgentPending::Permission(step)) => TerminalNotification::from_text(
                &format!("Claude wants to use {}", step.tool),
                step.summary.as_ref().map_or("", AsRef::as_ref),
            ),
            Self::Waiting(AgentPending::Questions(questions)) => TerminalNotification::from_text(
                "Claude asks",
                questions
                    .as_slice()
                    .first()
                    .map_or("", |question| question.text().as_ref()),
            ),
            Self::Waiting(AgentPending::Input(message)) => {
                TerminalNotification::from_text("Claude", message.as_ref())
            }
            Self::Errored(failure) => TerminalNotification::from_text(
                "Claude's turn failed",
                failure.message.as_ref().unwrap_or(&failure.kind).as_ref(),
            ),
        }
    }
}

/// Counts an agent's activity changes, so an answer names the activity it answers.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct AgentActivityRevision(u64);

impl AgentActivityRevision {
    #[must_use]
    pub const fn new(raw: u64) -> Self {
        Self(raw)
    }

    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }

    #[must_use]
    const fn next(self) -> Self {
        Self(self.0.wrapping_add(1))
    }
}

/// The share of its context window an agent uses, in whole percent.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct AgentContextUse(u8);

impl AgentContextUse {
    pub const fn try_new(percent: u8) -> Result<Self, AgentContextUseError> {
        if percent > 100 {
            return Err(AgentContextUseError);
        }
        Ok(Self(percent))
    }

    #[must_use]
    pub const fn percent(self) -> u8 {
        self.0
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
#[error("context use is a percentage from 0 through 100")]
pub struct AgentContextUseError;

/// A moment on the reporting machine's clock, in microseconds since the Unix epoch.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct AgentTime(i64);

impl AgentTime {
    #[must_use]
    pub const fn from_unix_micros(micros: i64) -> Self {
        Self(micros)
    }

    #[must_use]
    pub const fn unix_micros(self) -> i64 {
        self.0
    }
}

/// What one hook or status line run reported.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AgentEvent {
    SessionStarted,
    PromptSubmitted,
    ToolStarted {
        step: AgentStep,
        tool_use: Option<AgentToolUseId>,
    },
    PermissionRequested(AgentStep),
    QuestionsAsked {
        questions: AgentQuestions,
        tool_use: Option<AgentToolUseId>,
    },
    ToolFinished {
        tool_use: Option<AgentToolUseId>,
        /// The owner interrupted the call, which ends the turn.
        interrupted: bool,
    },
    /// Claude waited a minute at its prompt.
    Idle,
    InputRequested(AgentText),
    TurnStopped,
    TurnFailed(AgentFailure),
    SessionEnded,
    ContextMeasured(AgentContextUse),
}

impl AgentEvent {
    /// Whether the event proves the agent's activity, so it can register an unknown agent.
    const fn registers(&self) -> bool {
        !matches!(
            self,
            Self::Idle | Self::InputRequested(_) | Self::SessionEnded | Self::ContextMeasured(_)
        )
    }
}

/// One report from an agent in a pane of this machine's default tmux server.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentReport {
    pub conversation: AgentConversationId,
    pub pane: TerminalPaneId,
    pub observed_at: AgentTime,
    pub tasks: AgentTaskIds,
    pub event: AgentEvent,
}

/// A linked task with the title and status its agent's machine resolved, when it could.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentTask {
    pub id: AgentTaskId,
    pub summary: Option<AgentTaskSummary>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentTaskSummary {
    pub title: AgentText,
    pub status: AgentText,
}

/// An agent as clients see it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentStatus {
    pub conversation: AgentConversationId,
    pub session: SessionName,
    pub pane: TerminalPaneId,
    pub activity: AgentActivity,
    pub activity_revision: AgentActivityRevision,
    /// The latest tool call, while a turn runs or waits.
    pub step: Option<AgentStep>,
    pub turn_started_at: Option<AgentTime>,
    pub activity_changed_at: AgentTime,
    pub context: Option<AgentContextUse>,
    pub tasks: Vec<AgentTask>,
}

/// One machine's agents, in a stable order.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AgentStatuses(Vec<AgentStatus>);

impl AgentStatuses {
    pub fn try_new(agents: Vec<AgentStatus>) -> Result<Self, AgentStatusesError> {
        if agents.len() > AGENTS_MAX {
            return Err(AgentStatusesError::TooMany);
        }
        if agents
            .iter()
            .any(|agent| agent.tasks.len() > AGENT_TASKS_MAX)
        {
            return Err(AgentStatusesError::TooManyTasks);
        }
        let agents = Self::sorted(agents);
        let mut conversations: Vec<_> = agents.0.iter().map(|agent| &agent.conversation).collect();
        conversations.sort_unstable();
        if conversations.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(AgentStatusesError::Repeated);
        }
        Ok(agents)
    }

    /// Orders a registry's agents, which already holds each conversation once within the bounds.
    fn sorted(mut agents: Vec<AgentStatus>) -> Self {
        agents.sort_by(|left, right| {
            (left.session.as_ref(), &left.conversation)
                .cmp(&(right.session.as_ref(), &right.conversation))
        });
        Self(agents)
    }

    #[must_use]
    pub fn as_slice(&self) -> &[AgentStatus] {
        &self.0
    }

    #[must_use]
    pub fn into_vec(self) -> Vec<AgentStatus> {
        self.0
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum AgentStatusesError {
    #[error("a machine reports at most {AGENTS_MAX} agents")]
    TooMany,
    #[error("an agent links at most {AGENT_TASKS_MAX} tasks")]
    TooManyTasks,
    #[error("a machine reports each conversation once")]
    Repeated,
}

/// What this machine knows of another host's agents.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RemoteHostAgentsObservation {
    /// The host's first observation has not finished.
    Pending,
    Observed(AgentStatuses),
    /// Why the host cannot be observed; its agents are unknown.
    Unreachable(String),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RemoteHostAgents {
    pub host: RemoteHost,
    pub observation: RemoteHostAgentsObservation,
}

/// Every agent this machine knows: its own, then each configured host's in configuration order.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AgentsSnapshot {
    pub local: AgentStatuses,
    pub remote_hosts: Vec<RemoteHostAgents>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(value: &str) -> AgentText {
        AgentText::from_text(value).unwrap()
    }

    #[test]
    fn identifiers_accept_only_bounded_ascii_words() {
        assert!(AgentConversationId::try_new("468ca791-fd22_4a01".to_owned()).is_ok());
        for invalid in ["", "has space", "slash/es", "ünicode"] {
            assert_eq!(
                AgentConversationId::try_new(invalid.to_owned()),
                Err(AgentConversationIdError)
            );
        }
        assert!(AgentConversationId::try_new("a".repeat(129)).is_err());
        assert!(AgentTaskId::try_new("MUX-0290".to_owned()).is_ok());
        assert!(AgentTaskId::try_new("A".repeat(33)).is_err());
    }

    #[test]
    fn task_ids_are_bounded_and_distinct() {
        let id = |raw: &str| AgentTaskId::try_new(raw.to_owned()).unwrap();
        assert_eq!(
            AgentTaskIds::try_new(vec![id("MUX-1"), id("MUX-1")]),
            Err(AgentTaskIdsError::Repeated)
        );
        let many = (0..=AGENT_TASKS_MAX)
            .map(|index| id(&format!("MUX-{index}")))
            .collect();
        assert_eq!(AgentTaskIds::try_new(many), Err(AgentTaskIdsError::TooMany));
    }

    #[test]
    fn text_keeps_bounded_printable_text_and_decodes_only_that_form() {
        assert_eq!(
            text("  just\ttest\n -p  upload ").as_ref(),
            "just test -p upload"
        );
        assert_eq!(AgentText::from_text("\n\t"), None);
        assert_eq!(
            AgentText::from_text(&"x".repeat(300))
                .unwrap()
                .as_ref()
                .chars()
                .count(),
            AGENT_TEXT_CHARS_MAX
        );
        assert!(AgentText::try_new("just test".to_owned()).is_ok());
        assert_eq!(
            AgentText::try_new("just  test".to_owned()),
            Err(AgentTextError)
        );
    }

    #[test]
    fn questions_bound_their_options_and_count() {
        let question = |options: usize, multi_select| {
            AgentQuestion::try_new(None, text("Which?"), multi_select, vec![text("A"); options])
        };
        assert_eq!(question(0, false), Err(AgentQuestionError::OptionCount));
        assert_eq!(
            question(AGENT_QUESTION_OPTIONS_MAX + 1, false),
            Err(AgentQuestionError::OptionCount)
        );
        assert_eq!(
            AgentQuestions::try_new(Vec::new()),
            Err(AgentQuestionError::QuestionCount)
        );
        let single = AgentQuestions::try_new(vec![question(2, false).unwrap()]).unwrap();
        assert!(single.single_choice().is_some());
        let multi = AgentQuestions::try_new(vec![question(2, true).unwrap()]).unwrap();
        assert!(multi.single_choice().is_none());
        let two = AgentQuestions::try_new(vec![question(2, false).unwrap(); 2]).unwrap();
        assert!(two.single_choice().is_none());
    }

    #[test]
    fn only_agents_that_need_their_owner_have_a_notice() {
        let permission = AgentActivity::Waiting(AgentPending::Permission(AgentStep {
            tool: AgentToolName::from_text("Bash").unwrap(),
            summary: AgentText::from_text("just test"),
        }));
        assert_eq!(
            permission.owner_notice().map(|notice| notice.to_string()),
            Some("Claude wants to use Bash: just test".to_owned())
        );
        let failed = AgentActivity::Errored(AgentFailure {
            kind: text("overloaded"),
            message: None,
        });
        assert_eq!(
            failed.owner_notice().map(|notice| notice.to_string()),
            Some("Claude's turn failed: overloaded".to_owned())
        );
        assert_eq!(AgentActivity::Working.owner_notice(), None);
    }

    #[test]
    fn context_use_is_a_percentage() {
        assert_eq!(
            AgentContextUse::try_new(100).map(AgentContextUse::percent),
            Ok(100)
        );
        assert_eq!(AgentContextUse::try_new(101), Err(AgentContextUseError));
    }
}
