//! Claude Code and Codex agents running in this machine's tmux panes, as their hooks report them.

mod answer;
mod changes;
mod dialog_screen;
mod harness_mark;
mod overview;
mod registry;
mod session_mark;
mod summary;
mod thread;
mod thread_history;
mod thread_resume;
mod thread_review;
mod thread_search;
mod thread_sync;
pub mod thread_zones;
pub mod transcripts;
mod turn_questions;
mod working;

use std::{fmt, time::Duration};

pub use answer::{
    AGENT_FREE_ANSWER_CHARS_MAX, AgentAnswer, AgentAnswerError, AgentFreeAnswer,
    AgentFreeAnswerError, AgentInput, AgentInputTarget, AgentKeystroke, AgentQuestionAnswer,
    AgentQuestionAnswerError, AgentQuestionAnswers, AgentQuestionAnswersParseError,
};
pub use changes::{
    AgentStatusesChanges, AgentsChangesError, AgentsSnapshotChanges, RemoteHostAgentsChange,
    RemoteHostAgentsObservationChange,
};
pub use dialog_screen::AgentDialogScreen;
pub use harness_mark::HarnessMark;
pub use overview::{AgentAnswerChoices, AgentElapsed, AgentKey, AgentsOverview, HostedAgent};
pub use registry::{
    AGENT_TURN_CONTINUES_MAX, AgentContinue, AgentPaneObservation, AgentProcessLiveness,
    AgentRegistry, AgentReportOutcome, ClaudeLiveSession, ClaudeSessionStatus,
};
pub use session_mark::SessionMark;
pub use summary::{
    AGENTS_SUMMARY_AGENTS_MAX, AgentSummary, AgentSummaryState, AgentsSummary, AgentsSummaryError,
};
use thiserror::Error;
pub use thread::{
    AgentHostName, AgentOwnerEpoch, AgentRowMerge, AgentStoreIncarnation, AgentSubagentStop,
    AgentSubagents, AgentSyncRevision, AgentThread, AgentThreadAdoption, AgentThreadEnd,
    AgentThreadEndReason, AgentThreadKey, AgentThreadOwnership, AgentThreadVersion,
};
pub use thread_history::{
    AGENT_CLOSED_THREADS_PAGE_DEFAULT, AGENT_CLOSED_THREADS_PAGE_MAX, AGENT_THREADS_CLOSED_SHOWN,
    AGENT_THREADS_UNCLOSED_SHOWN_MAX, AgentClosedThreadsCursor, AgentClosedThreadsPage,
    AgentHostSync, AgentThreadHistory, AgentThreadHost, AgentThreadListing, AgentThreadPeers,
};
pub use thread_resume::{AgentResumeCommand, AgentResumedSession, AgentResumedSessionKind};
pub use thread_review::{
    AGENT_THREAD_SETTLE_AFTER, AgentReviewEpoch, AgentThreadReview, AgentThreadReviewDecision,
    AgentThreadReviewState,
};
pub use thread_search::{
    AGENT_THREAD_SEARCH_CHARS_MAX, AGENT_THREAD_SEARCH_WORDS_MAX, AgentThreadSearch,
    AgentThreadSearchError,
};
pub use thread_sync::{
    AgentSyncAnnouncement, AgentSyncCursor, AgentSyncRow, AgentSyncRowContent, AgentSyncRows,
    AgentSyncRowsError,
};
pub use turn_questions::{
    AGENT_TURN_MESSAGE_CHARS_MAX, AGENT_TURN_QUESTIONS_MAX, AgentTurnMessage,
    AgentTurnMessageError, AgentTurnQuestion, AgentTurnQuestionOptions, AgentTurnQuestions,
    AgentTurnQuestionsError,
};
pub use working::{AgentsActivity, AgentsWorking};

use crate::{
    RemoteHost, SessionName,
    terminal_activity::{TerminalNotification, TerminalPaneId},
    text::bounded_text,
};

/// Bounds the agents one machine reports.
pub const AGENTS_MAX: usize = 64;
/// An agent links the tasks of the pwf session that started it.
pub const AGENT_TASKS_MAX: usize = pwf_models::session::SESSION_TASKS_MAX;
pub const AGENT_QUESTIONS_MAX: usize = 4;
/// A digit key chooses an option, so a question offers at most nine.
pub const AGENT_QUESTION_OPTIONS_MAX: usize = 9;
/// Bounds the subagents and background agents one agent tracks as running.
pub const AGENT_SUBAGENTS_MAX: usize = 32;
/// How long an agent's open turn goes without a report or a running call before it counts as
/// silent. A model call that writes a long answer or file reports nothing until it ends.
pub const AGENT_SILENCE_AFTER: Duration = Duration::from_mins(10);
const AGENT_IDENTIFIER_BYTES_MAX: usize = 128;
const AGENT_PATH_BYTES_MAX: usize = 4096;
const AGENT_TASK_ID_BYTES_MAX: usize = 32;
const AGENT_TOOL_NAME_CHARS_MAX: usize = 64;
const AGENT_SUBAGENT_TYPE_CHARS_MAX: usize = 64;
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

/// A subagent or background agent of a conversation, its hooks' `agent_id`.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct AgentSubagentId(String);

impl AgentSubagentId {
    pub fn try_new(value: String) -> Result<Self, AgentSubagentIdError> {
        if is_identifier(&value, AGENT_IDENTIFIER_BYTES_MAX) {
            Ok(Self(value))
        } else {
            Err(AgentSubagentIdError)
        }
    }
}

impl AsRef<str> for AgentSubagentId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
#[error("subagent IDs are 1 to 128 ASCII letters, digits, hyphens, or underscores")]
pub struct AgentSubagentIdError;

/// Distinct subagents, at most [`AGENT_SUBAGENTS_MAX`].
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AgentSubagentIds(Vec<AgentSubagentId>);

impl AgentSubagentIds {
    /// Keeps the first [`AGENT_SUBAGENTS_MAX`] distinct IDs, in order.
    #[must_use]
    pub fn from_ids(ids: impl IntoIterator<Item = AgentSubagentId>) -> Self {
        let mut kept = Vec::new();
        for id in ids {
            if kept.len() == AGENT_SUBAGENTS_MAX {
                break;
            }
            if !kept.contains(&id) {
                kept.push(id);
            }
        }
        Self(kept)
    }

    #[must_use]
    pub fn as_slice(&self) -> &[AgentSubagentId] {
        &self.0
    }
}

/// The Claude Code configuration home a conversation runs under, as an absolute
/// `CLAUDE_CONFIG_DIR` names it.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct ClaudeHome(String);

fn is_agent_path(value: &str) -> bool {
    value.starts_with('/')
        && value.len() <= AGENT_PATH_BYTES_MAX
        && !value.chars().any(char::is_control)
}

impl ClaudeHome {
    pub fn try_new(value: String) -> Result<Self, ClaudeHomeError> {
        if is_agent_path(&value) {
            Ok(Self(value))
        } else {
            Err(ClaudeHomeError)
        }
    }
}

impl AsRef<str> for ClaudeHome {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ClaudeHome {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
#[error("Claude homes are absolute paths of at most 4096 bytes without control characters")]
pub struct ClaudeHomeError;

/// The directory a conversation works in, as its hooks' `cwd` names it.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct AgentWorkingDirectory(String);

impl AgentWorkingDirectory {
    pub fn try_new(value: String) -> Result<Self, AgentWorkingDirectoryError> {
        if is_agent_path(&value) {
            Ok(Self(value))
        } else {
            Err(AgentWorkingDirectoryError)
        }
    }
}

impl AsRef<str> for AgentWorkingDirectory {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for AgentWorkingDirectory {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
#[error("working directories are absolute paths of at most 4096 bytes without control characters")]
pub struct AgentWorkingDirectoryError;

/// The coding agent a conversation runs in, which clients mark with its maker's icon.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum AgentHarness {
    #[default]
    ClaudeCode,
    Codex,
}

impl AgentHarness {
    pub const ALL: [Self; 2] = [Self::ClaudeCode, Self::Codex];

    /// What notifications call the agent.
    #[must_use]
    pub const fn agent_name(self) -> &'static str {
        match self {
            Self::ClaudeCode => "Claude",
            Self::Codex => "Codex",
        }
    }

    /// The command that runs the agent in a shell.
    #[must_use]
    pub const fn command(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude",
            Self::Codex => "codex",
        }
    }
}

/// Codex can flash this title while it keeps working with a question queued.
#[must_use]
pub fn codex_action_required(title: &str) -> bool {
    matches!(title, "[ ! ] Action Required" | "[ . ] Action Required")
}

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

bounded_text!(
    /// What kind of agent a subagent is, its hooks' `agent_type`, such as `general-purpose` or
    /// `Explore`.
    AgentSubagentType,
    AgentSubagentTypeError,
    AGENT_SUBAGENT_TYPE_CHARS_MAX,
    "subagent types are empty, unprintable, or too long"
);

/// A subagent a hook names, with its type when the hook names one.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentSubagent {
    pub id: AgentSubagentId,
    pub agent_type: Option<AgentSubagentType>,
}

/// A tool call: its tool and a one-line summary such as its command, path, or URL.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentStep {
    pub tool: AgentToolName,
    pub summary: Option<AgentText>,
}

/// Claude Code's Code Mode tool that runs a script, which its `description` summarizes.
const CODE_MODE_SCRIPT_TOOL: &str = "REPL";
/// Code Mode's tool that waits for its scripts' results and other events.
const CODE_MODE_WAIT_TOOL: &str = "Poll";

impl AgentToolName {
    /// Whether this is Code Mode's tool, which runs a script.
    #[must_use]
    pub fn runs_code_mode_script(&self) -> bool {
        self.as_ref() == CODE_MODE_SCRIPT_TOOL
    }
}

impl AgentStep {
    fn runs_script(&self) -> bool {
        self.tool.runs_code_mode_script()
    }

    fn waits(&self) -> bool {
        self.tool.as_ref() == CODE_MODE_WAIT_TOOL
    }

    /// Whether this call's step takes the place of `shown` on the agent's line: a Code Mode
    /// script keeps the line through its wait and the calls its code makes, until the next
    /// script, and a wait leaves any other step shown.
    #[must_use]
    pub fn replaces(&self, shown: Option<&Self>) -> bool {
        match shown {
            None => true,
            Some(shown) if shown.runs_script() => self.runs_script(),
            Some(_) => !self.waits(),
        }
    }

    /// How a line names a Code Mode step: a script by its description and a wait by what it
    /// waits for; `None` for every other tool, which each client names its own way.
    #[must_use]
    pub fn code_mode_line(&self) -> Option<String> {
        if self.runs_script() {
            return Some(
                self.summary
                    .as_ref()
                    .map_or_else(|| "Running a script".to_owned(), ToString::to_string),
            );
        }
        self.waits().then(|| "Waiting for results".to_owned())
    }
}

/// One question of an `AskUserQuestion` call.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentQuestion {
    header: Option<AgentText>,
    text: AgentText,
    multi_select: bool,
    options: Vec<AgentText>,
    /// One per option.
    descriptions: Vec<Option<AgentText>>,
    /// Whether some option carries a preview.
    option_previews: bool,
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
        let descriptions = vec![None; options.len()];
        Ok(Self {
            header,
            text,
            multi_select,
            options,
            descriptions,
            option_previews: false,
        })
    }

    /// Describes each option, in option order.
    pub fn with_descriptions(
        self,
        descriptions: Vec<Option<AgentText>>,
    ) -> Result<Self, AgentQuestionError> {
        if descriptions.len() != self.options.len() {
            return Err(AgentQuestionError::UnmatchedDescriptions);
        }
        Ok(Self {
            descriptions,
            ..self
        })
    }

    /// Marks that some option carries a preview.
    #[must_use]
    pub fn with_option_previews(self) -> Self {
        Self {
            option_previews: true,
            ..self
        }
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

    /// One per option.
    #[must_use]
    pub fn descriptions(&self) -> &[Option<AgentText>] {
        &self.descriptions
    }

    #[must_use]
    pub const fn has_option_previews(&self) -> bool {
        self.option_previews
    }

    /// Whether Claude Code's dialog shows the question with a preview pane beside its options,
    /// as it does for a single-select question whose options carry previews. That dialog offers
    /// no own-answer field, and choosing an option there takes Enter after its digit.
    #[must_use]
    pub const fn shows_previews(&self) -> bool {
        self.option_previews && !self.multi_select
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum AgentQuestionError {
    #[error("a question offers 1 to {AGENT_QUESTION_OPTIONS_MAX} options")]
    OptionCount,
    #[error("a question call asks 1 to {AGENT_QUESTIONS_MAX} questions")]
    QuestionCount,
    #[error("a question describes each of its options once")]
    UnmatchedDescriptions,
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

/// The kinds of failure that come from the API or the network rather than the account or the
/// request, as Claude Code names them.
const AGENT_FAILURE_KINDS_TRANSIENT: [&str; 2] = ["server_error", "overloaded"];
/// Claude Code's kind for a refused request, including an exhausted plan.
const AGENT_FAILURE_KIND_RATE_LIMIT: &str = "rate_limit";
/// What Claude Code shows for a refused request that names no plan limit.
const AGENT_FAILURE_MESSAGE_UNEXPLAINED: &str = "No response requested.";

impl AgentFailure {
    /// Whether the failure is likely to pass on its own, so continuing the turn after a wait can
    /// succeed: a lost connection, a server error, an overloaded API, or a refused request that
    /// names no plan limit. An exhausted plan, a login, billing, or request problem is not.
    #[must_use]
    pub fn is_transient(&self) -> bool {
        let kind = self.kind.as_ref();
        AGENT_FAILURE_KINDS_TRANSIENT.contains(&kind)
            || (kind == AGENT_FAILURE_KIND_RATE_LIMIT
                && self.message.as_ref().map(AsRef::as_ref)
                    == Some(AGENT_FAILURE_MESSAGE_UNEXPLAINED))
    }
}

/// How a turn that left its agent done ended.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum AgentTurnEnding {
    /// Claude finished its answer.
    Answered,
    /// The owner interrupted the turn or denied a call, or it stopped without a report.
    Aborted,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AgentActivity {
    Working,
    Waiting(AgentPending),
    /// No turn runs; the ending is absent until a turn ends after the agent registered.
    Done(Option<AgentTurnEnding>),
    Errored(AgentFailure),
}

impl AgentActivity {
    /// Whether the agent waits on its owner, who answers a waiting agent or retries a failed turn.
    #[must_use]
    pub const fn needs_owner(&self) -> bool {
        matches!(self, Self::Waiting(_) | Self::Errored(_))
    }

    /// What a notification says while the agent needs its owner, or once its turn finished, for
    /// an agent running in `harness`.
    #[must_use]
    pub fn attention_notice(&self, harness: AgentHarness) -> Option<TerminalNotification> {
        let agent = harness.agent_name();
        match self {
            Self::Working | Self::Done(None | Some(AgentTurnEnding::Aborted)) => None,
            Self::Done(Some(AgentTurnEnding::Answered)) => {
                TerminalNotification::from_text(&format!("{agent} finished"), "")
            }
            Self::Waiting(AgentPending::Permission(step)) => TerminalNotification::from_text(
                &format!("{agent} wants to use {}", step.tool),
                step.summary.as_ref().map_or("", AsRef::as_ref),
            ),
            Self::Waiting(AgentPending::Questions(questions)) => TerminalNotification::from_text(
                &format!("{agent} asks"),
                questions
                    .as_slice()
                    .first()
                    .map_or("", |question| question.text().as_ref()),
            ),
            Self::Waiting(AgentPending::Input(message)) => {
                TerminalNotification::from_text(agent, message.as_ref())
            }
            Self::Errored(failure) => TerminalNotification::from_text(
                &format!("{agent}'s turn failed"),
                failure.message.as_ref().unwrap_or(&failure.kind).as_ref(),
            ),
        }
    }
}

/// Whether a thread has taken a turn: one that has not, as a session started without a prompt,
/// has nothing to review while it idles.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum AgentTurnsTaken {
    None,
    AtLeastOne,
}

impl AgentTurnsTaken {
    /// What a thread's `activity` and the start of its latest turn say: it took none while it
    /// is done with no turn started or ended, and every other activity is or follows a turn.
    #[must_use]
    pub const fn new(activity: &AgentActivity, turn_started_at: Option<AgentTime>) -> Self {
        match (activity, turn_started_at) {
            (AgentActivity::Done(None), None) => Self::None,
            _ => Self::AtLeastOne,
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

/// Input tokens in an agent's context window, as its status line counts them.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct AgentContextTokens(u64);

impl AgentContextTokens {
    #[must_use]
    pub const fn new(tokens: u64) -> Self {
        Self(tokens)
    }

    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// How long the prompt cache keeps an entry after the request that last wrote it.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum AgentCacheTtl {
    FiveMinutes,
    OneHour,
}

/// A warm prompt cache: its lifetime and when it goes cold.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct AgentPromptCache {
    pub ttl: AgentCacheTtl,
    pub expires_at: AgentTime,
}

/// What one status line run measured.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AgentStatusLine {
    pub context: Option<AgentContextUse>,
    pub context_tokens: Option<AgentContextTokens>,
    /// Absent while the cache is cold or before Claude's first response.
    pub prompt_cache: Option<AgentPromptCache>,
    /// The conversation's title, which Claude generates and `/rename` replaces.
    pub session_name: Option<AgentText>,
}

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

    #[must_use]
    pub fn saturating_add(self, duration: Duration) -> Self {
        let micros = i64::try_from(duration.as_micros()).unwrap_or(i64::MAX);
        Self(self.0.saturating_add(micros))
    }
}

/// How a session began, as its `SessionStart` hook's `source` says.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum AgentSessionStartSource {
    /// `/clear` replaced its pane's conversation with this one.
    Clear,
    /// A start, resume, or compaction, or a source this version does not read.
    Other,
}

/// Why a session ended, as its `SessionEnd` hook's `reason` says.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum AgentSessionEndReason {
    /// `/clear` ended it, which closes its thread.
    Clear,
    /// An exit, logout, or a reason this version does not read.
    Other,
}

/// What one hook or status line run reported.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AgentEvent {
    SessionStarted(AgentSessionStartSource),
    PromptSubmitted,
    /// Claude Code's Code Mode handed Claude the output of code that ran in the background,
    /// which starts a turn when Claude is idle.
    CodeOutputDelivered,
    ToolStarted {
        step: AgentStep,
        tool_use: Option<AgentToolUseId>,
        /// The subagent that made the call, whose calls the main thread's activity does not
        /// follow.
        subagent: Option<AgentSubagent>,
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
        subagent: Option<AgentSubagent>,
    },
    /// The main thread started writing a message.
    AnswerStarted,
    /// The main thread finished writing a message.
    AnswerFinished,
    SubagentStarted(AgentSubagent),
    SubagentStopped(AgentSubagentId),
    /// Claude waited a minute at its prompt.
    Idle,
    InputRequested(AgentText),
    TurnStopped {
        /// The subagents still running as the turn stopped, when Claude listed them.
        background_subagents: Option<AgentSubagentIds>,
        /// The turn's final message, when the harness hands it.
        message: Option<AgentTurnMessage>,
    },
    TurnFailed(AgentFailure),
    SessionEnded(AgentSessionEndReason),
    StatusMeasured(AgentStatusLine),
}

impl AgentEvent {
    /// Whether the event proves the agent's activity, so it can register an unknown agent.
    #[must_use]
    pub const fn registers(&self) -> bool {
        !matches!(
            self,
            Self::AnswerStarted
                | Self::AnswerFinished
                | Self::SubagentStarted(_)
                | Self::SubagentStopped(_)
                | Self::Idle
                | Self::InputRequested(_)
                | Self::SessionEnded(_)
                | Self::StatusMeasured(_)
        )
    }

    /// The subagent whose tool call the event reports.
    const fn calling_subagent(&self) -> Option<&AgentSubagent> {
        match self {
            Self::ToolStarted { subagent, .. } | Self::ToolFinished { subagent, .. } => {
                subagent.as_ref()
            }
            _ => None,
        }
    }
}

/// One report from an agent in a pane of the multiplexer this machine drives; before the
/// server takes it, `Pane` holds the panes the agent's environment names instead.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentReport<Pane = TerminalPaneId> {
    pub thread: AgentThreadKey,
    pub pane: Pane,
    pub observed_at: AgentTime,
    pub tasks: AgentTaskIds,
    /// Absent for the default home and for Codex.
    pub claude_home: Option<ClaudeHome>,
    /// Absent when the hook names none; the agent keeps the last one reported.
    pub working_directory: Option<AgentWorkingDirectory>,
    pub event: AgentEvent,
}

impl<Pane> AgentReport<Pane> {
    /// The same report from `pane`.
    #[must_use]
    pub fn with_pane<Other>(self, pane: Other) -> AgentReport<Other> {
        let Self {
            thread,
            pane: _,
            observed_at,
            tasks,
            claude_home,
            working_directory,
            event,
        } = self;
        AgentReport {
            thread,
            pane,
            observed_at,
            tasks,
            claude_home,
            working_directory,
            event,
        }
    }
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

/// An answer typed into the question dialog an agent waits on, which Claude Code has not
/// reported closing. It lasts while the agent waits at the activity revision it answered.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct AgentTypedAnswer {
    typed_at: AgentTime,
}

impl AgentTypedAnswer {
    #[must_use]
    pub const fn new(typed_at: AgentTime) -> Self {
        Self { typed_at }
    }

    #[must_use]
    pub const fn typed_at(self) -> AgentTime {
        self.typed_at
    }
}

/// An agent as clients see it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentStatus {
    pub thread: AgentThreadKey,
    pub session: SessionName,
    pub pane: TerminalPaneId,
    pub activity: AgentActivity,
    pub activity_revision: AgentActivityRevision,
    /// The latest tool call, while a turn runs or waits.
    pub step: Option<AgentStep>,
    /// When its latest turn started, kept once the turn ends; absent until one starts.
    pub turn_started_at: Option<AgentTime>,
    pub activity_changed_at: AgentTime,
    pub context: Option<AgentContextUse>,
    pub tasks: Vec<AgentTask>,
    /// The tool of the main thread's latest call still running.
    pub running_tool: Option<AgentToolName>,
    /// Whether the main thread is writing a message.
    pub answering: bool,
    /// Subagents and background agents still running, even while the agent is done.
    pub live_subagents: u32,
    /// The types of the live subagents whose hooks named one, in the order they started; a
    /// machine that predates them sends none, so clients show the count alone.
    pub live_subagent_types: Vec<AgentSubagentType>,
    pub prompt_cache: Option<AgentPromptCache>,
    pub context_tokens: Option<AgentContextTokens>,
    /// The conversation's title, which Claude generates and `/rename` replaces.
    pub title: Option<AgentText>,
    /// Absent for the default home and for Codex.
    pub claude_home: Option<ClaudeHome>,
    /// When the agent last reported, while its turn has stayed open without a report or a running
    /// call for [`AGENT_SILENCE_AFTER`]; a machine that predates silence sends none.
    pub silent_since: Option<AgentTime>,
    /// An answer typed into the question dialog the agent waits on, while that dialog stays
    /// open; a machine that predates it sends none.
    pub typed_answer: Option<AgentTypedAnswer>,
    /// Whether its machine continues the turn that failed by itself, which waits or is being
    /// typed; a machine that predates it sends none.
    pub retrying: bool,
    /// What the final message of the turn the agent finished asks its owner, while the agent
    /// stays at that turn's end, once its machine detected it; a machine that detects none or
    /// predates detection sends none.
    pub turn_questions: Option<AgentTurnQuestions>,
}

impl AgentStatus {
    #[must_use]
    pub const fn turns_taken(&self) -> AgentTurnsTaken {
        AgentTurnsTaken::new(&self.activity, self.turn_started_at)
    }

    /// Whether a turn runs and keeps reporting, or subagents still work for the agent.
    #[must_use]
    pub const fn is_working(&self) -> bool {
        (matches!(self.activity, AgentActivity::Working) && self.silent_since.is_none())
            || self.is_delegating()
    }

    /// A done agent whose subagents still work for it, which clients show as working.
    #[must_use]
    pub const fn is_delegating(&self) -> bool {
        matches!(self.activity, AgentActivity::Done(_)) && self.live_subagents > 0
    }

    /// Whether its turn ended answered with no subagent left working for it.
    #[must_use]
    pub const fn is_finished(&self) -> bool {
        matches!(
            self.activity,
            AgentActivity::Done(Some(AgentTurnEnding::Answered))
        ) && self.live_subagents == 0
    }

    /// Whether the agent raised attention on its session since `previous`, as its own machine
    /// does when it starts needing its owner or finishes a turn.
    #[must_use]
    pub fn raised_attention_since(&self, previous: &Self) -> bool {
        let went_silent = self.silent_since.is_some() && previous.silent_since.is_none();
        went_silent
            || (self.activity_revision != previous.activity_revision
                && (self.activity.needs_owner() || self.is_finished()))
    }

    /// What a notification says while the agent is silent, needs its owner, or once its turn
    /// finished.
    #[must_use]
    pub fn attention_notice(&self) -> Option<TerminalNotification> {
        if self.silent_since.is_some() {
            return TerminalNotification::from_text(
                &format!("{} went silent", self.thread.harness.agent_name()),
                &format!(
                    "Nothing reported for {} minutes",
                    AGENT_SILENCE_AFTER.as_secs() / 60
                ),
            );
        }
        self.activity.attention_notice(self.thread.harness)
    }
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
        let mut threads: Vec<_> = agents.0.iter().map(|agent| &agent.thread).collect();
        threads.sort_unstable();
        if threads.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(AgentStatusesError::Repeated);
        }
        Ok(agents)
    }

    /// Orders a registry's agents, which already holds each thread once within the bounds.
    fn sorted(mut agents: Vec<AgentStatus>) -> Self {
        agents.sort_by(|left, right| {
            (left.session.as_ref(), &left.thread).cmp(&(right.session.as_ref(), &right.thread))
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
    #[error("a machine reports each thread once")]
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
    pub connection: crate::RemoteHostConnection,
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
    fn codex_action_required_matches_both_frames_of_the_title() {
        assert!(codex_action_required("[ ! ] Action Required"));
        assert!(codex_action_required("[ . ] Action Required"));
        assert!(!codex_action_required("Notes on [ ! ] Action Required"));
        assert!(!codex_action_required("Working"));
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
    fn claude_homes_and_working_directories_are_absolute_printable_paths() {
        assert!(ClaudeHome::try_new("/home/ana/.claude-work".to_owned()).is_ok());
        assert!(AgentWorkingDirectory::try_new("/work/orchard".to_owned()).is_ok());
        for invalid in ["", "~/.claude", "relative/.claude", "/home/ana/\n.claude"] {
            assert_eq!(
                ClaudeHome::try_new(invalid.to_owned()),
                Err(ClaudeHomeError)
            );
            assert_eq!(
                AgentWorkingDirectory::try_new(invalid.to_owned()),
                Err(AgentWorkingDirectoryError)
            );
        }
        assert!(ClaudeHome::try_new(format!("/{}", "a".repeat(4096))).is_err());
    }

    #[test]
    fn subagent_ids_keep_the_first_distinct_ones_within_the_bound() {
        let id = |raw: String| AgentSubagentId::try_new(raw).unwrap();
        let ids = AgentSubagentIds::from_ids(
            ["a", "b", "a"]
                .into_iter()
                .map(str::to_owned)
                .chain((0..40).map(|index| format!("s{index}")))
                .map(id),
        );
        assert_eq!(ids.as_slice().len(), AGENT_SUBAGENTS_MAX);
        assert_eq!(
            ids.as_slice()[..2],
            [id("a".to_owned()), id("b".to_owned())]
        );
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
    fn questions_describe_each_option_once() {
        let question =
            AgentQuestion::try_new(None, text("Which?"), false, vec![text("A"), text("B")])
                .unwrap();
        assert_eq!(question.descriptions(), [None, None]);
        assert_eq!(
            question.clone().with_descriptions(vec![None]),
            Err(AgentQuestionError::UnmatchedDescriptions)
        );
        let described = question
            .with_descriptions(vec![Some(text("First")), None])
            .unwrap();
        assert_eq!(described.descriptions()[0], Some(text("First")));
    }

    #[test]
    fn agents_that_need_their_owner_or_finished_have_a_notice() {
        let permission = AgentActivity::Waiting(AgentPending::Permission(AgentStep {
            tool: AgentToolName::from_text("Bash").unwrap(),
            summary: AgentText::from_text("just test"),
        }));
        assert_eq!(
            permission
                .attention_notice(AgentHarness::ClaudeCode)
                .map(|notice| notice.to_string()),
            Some("Claude wants to use Bash: just test".to_owned())
        );
        let failed = AgentActivity::Errored(AgentFailure {
            kind: text("overloaded"),
            message: None,
        });
        assert_eq!(
            failed
                .attention_notice(AgentHarness::ClaudeCode)
                .map(|notice| notice.to_string()),
            Some("Claude's turn failed: overloaded".to_owned())
        );
        assert_eq!(
            AgentActivity::Done(Some(AgentTurnEnding::Answered))
                .attention_notice(AgentHarness::Codex)
                .map(|notice| notice.to_string()),
            Some("Codex finished".to_owned())
        );
        assert_eq!(
            AgentActivity::Working.attention_notice(AgentHarness::ClaudeCode),
            None
        );
        assert_eq!(
            AgentActivity::Done(Some(AgentTurnEnding::Aborted))
                .attention_notice(AgentHarness::Codex),
            None
        );
    }

    #[test]
    fn only_failures_of_the_api_or_network_are_transient() {
        let failure = |kind: &str, message: Option<&str>| AgentFailure {
            kind: text(kind),
            message: message.map(text),
        };
        assert!(failure("server_error", Some("API Error: Connection error.")).is_transient());
        assert!(failure("overloaded", None).is_transient());
        assert!(failure("rate_limit", Some("No response requested.")).is_transient());
        assert!(
            !failure(
                "rate_limit",
                Some("You've hit your 5-hour limit · resets 5:10pm")
            )
            .is_transient()
        );
        for kind in [
            "billing_error",
            "authentication_failed",
            "invalid_request",
            "unknown",
        ] {
            assert!(!failure(kind, None).is_transient(), "{kind}");
        }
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
