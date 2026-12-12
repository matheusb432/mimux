use std::{collections::HashSet, fmt, path::Path, str::FromStr};

use nutype::nutype;
use thiserror::Error;

use crate::{project::ProjectId, task::TaskId};

pub mod options;

/// Maximum Unicode scalar count accepted for one pushed prompt.
pub const PUSHED_PROMPT_CHAR_MAX: usize = 2000;

/// The most tasks one pwf session takes. Its agent links those tasks through `PWF_SESSION`, so
/// mimux bounds an agent's linked tasks by this too.
pub const SESSION_TASKS_MAX: usize = 8;

/// Frontends stop a setup command that has not finished in this time.
pub const SESSION_SETUP_DURATION_MAX: std::time::Duration = std::time::Duration::from_mins(30);

/// Stores the task IDs dispatched together in one agent session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionTaskIds(Vec<TaskId>);

impl SessionTaskIds {
    /// Creates one bounded, unique, single-project task-ID collection.
    ///
    /// Input order is retained for prompt construction. Compound session
    /// identity is sorted independently through [`Self::identity`].
    ///
    /// # Errors
    ///
    /// Returns [`SessionTaskIdsError`] when the collection is empty, exceeds
    /// the session limit, repeats an ID, or spans more than one project.
    pub fn try_new(
        task_ids: impl IntoIterator<Item = TaskId>,
    ) -> Result<Self, SessionTaskIdsError> {
        let task_ids = task_ids.into_iter().collect::<Vec<_>>();
        let Some(first) = task_ids.first() else {
            return Err(SessionTaskIdsError::Empty);
        };
        if task_ids.len() > SESSION_TASKS_MAX {
            return Err(SessionTaskIdsError::TooMany {
                count: task_ids.len(),
                max: SESSION_TASKS_MAX,
            });
        }

        let expected_project = first.project_id();
        let mut seen = HashSet::with_capacity(task_ids.len());
        if let Some(id) = task_ids.iter().find(|task_id| !seen.insert(*task_id)) {
            return Err(SessionTaskIdsError::Duplicate { id: id.clone() });
        }
        if let Some(id) = task_ids
            .iter()
            .find(|task_id| task_id.project_id() != expected_project)
        {
            return Err(SessionTaskIdsError::MixedProjects {
                id: id.clone(),
                expected: expected_project.clone(),
                actual: id.project_id().clone(),
            });
        }

        Ok(Self(task_ids))
    }

    /// Returns task IDs in their supplied order.
    pub fn iter(&self) -> impl ExactSizeIterator<Item = &TaskId> {
        self.0.iter()
    }

    /// Returns the first task ID.
    #[must_use]
    pub fn first(&self) -> &TaskId {
        &self.0[0]
    }

    /// Returns whether this collection contains one task.
    #[must_use]
    pub fn is_singleton(&self) -> bool {
        self.0.len() == 1
    }

    /// Returns the shared project ID.
    #[must_use]
    pub fn project_id(&self) -> &ProjectId {
        self.first().project_id()
    }

    /// Returns the stable session identity.
    ///
    /// Singleton identity remains the canonical task ID for compatibility.
    /// Compound identity uses ascending compact lowercase task IDs.
    #[must_use]
    pub fn identity(&self) -> SessionIdentity {
        if self.is_singleton() {
            return SessionIdentity(self.first().to_string());
        }
        SessionIdentity(self.sorted_compact_ids(","))
    }

    /// Names the session's worktree directory and branch: ascending compact IDs joined by `-`,
    /// such as `pwf218` or `pwf125-pwf154`.
    #[must_use]
    pub fn branch(&self) -> SessionBranch {
        SessionBranch(self.sorted_compact_ids("-"))
    }

    fn sorted_compact_ids(&self, separator: &str) -> String {
        let mut task_ids = self.0.iter().collect::<Vec<_>>();
        task_ids.sort_unstable();
        task_ids
            .into_iter()
            .map(TaskId::compact)
            .collect::<Vec<_>>()
            .join(separator)
    }
}

/// Names one session to its user: see [`SessionTaskIds::identity`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionIdentity(String);

impl fmt::Display for SessionIdentity {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl AsRef<str> for SessionIdentity {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

/// Names a session's Git branch and worktree directory: see [`SessionTaskIds::branch`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionBranch(String);

impl fmt::Display for SessionBranch {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl AsRef<str> for SessionBranch {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

/// Stores the shell command that prepares a new session worktree, such as `just setup`.
#[nutype(
    sanitize(trim),
    validate(not_empty, len_char_max = 2000, predicate = |command| !command.contains('\0')),
    derive(Debug, Clone, PartialEq, Eq, AsRef, Display, FromStr),
)]
pub struct WorktreeSetupCommand(String);

/// Reports an invalid collection of task IDs for one session.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SessionTaskIdsError {
    #[error("a session requires at least one task ID")]
    Empty,
    #[error("a session accepts at most {max} task IDs (received {count})")]
    TooMany { count: usize, max: usize },
    #[error("duplicate session task ID '{id}'")]
    Duplicate { id: TaskId },
    #[error(
        "session task '{id}' belongs to project '{actual}', but all tasks must belong to '{expected}'"
    )]
    MixedProjects {
        id: TaskId,
        expected: ProjectId,
        actual: ProjectId,
    },
}

/// Identifies a user-configured session context snippet.
#[nutype(
    validate(not_empty, len_char_max = 64, predicate = |value| value.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))),
    derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, AsRef, Display, FromStr),
)]
pub struct SessionSnippetId(String);

impl SessionSnippetId {
    /// The built-in snippet that starts a session in its Git worktree.
    pub const WORKTREE: &str = "w";

    #[must_use]
    pub fn is_worktree(&self) -> bool {
        self.as_ref() == Self::WORKTREE
    }
}

/// Stores bounded, non-empty session prompt text.
#[nutype(
    sanitize(trim),
    validate(not_empty, len_char_max = PUSHED_PROMPT_CHAR_MAX),
    derive(Debug, Clone, PartialEq, Eq, AsRef, Display, FromStr),
)]
pub struct PushedPrompt(String);

/// Stores the rendered title assigned to an agent session.
#[nutype(derive(Debug, Clone, PartialEq, Eq, AsRef, Display))]
pub struct SessionThreadTitle(String);

/// A Codex thread, as `thread/start` returns it and as Codex names the calling thread in each MCP
/// tool call's `_meta`; its characters also make it a safe file name.
#[nutype(
    validate(not_empty, len_char_max = 64, predicate = |value| value.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')),
    derive(Debug, Clone, PartialEq, Eq, Hash, AsRef, Display, FromStr),
)]
pub struct CodexThreadId(String);

/// Linux's `MAX_ARG_STRLEN` caps one process argument at 128 KiB, including its terminating NUL,
/// and a Codex launch whose app-server cannot queue the prompt passes it as one argument.
pub const LAUNCH_PROMPT_BYTES_MAX: usize = 128 * 1024 - 1;

/// Stores the complete prompt of an agent launch, short enough for one process argument.
#[nutype(
    validate(predicate = |prompt| prompt.len() <= LAUNCH_PROMPT_BYTES_MAX),
    derive(Debug, Clone, PartialEq, Eq, AsRef, Display),
)]
pub struct LaunchPrompt(String);

/// The rooted directory an agent session starts in. It crosses the wire as text, so it is Unicode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionWorkingDirectory(String);

impl SessionWorkingDirectory {
    /// Validates the directory an agent session starts in.
    ///
    /// # Errors
    ///
    /// Returns [`SessionWorkingDirectoryError`] when `path` has no root or is not valid Unicode.
    pub fn try_from_path(path: &Path) -> Result<Self, SessionWorkingDirectoryError> {
        let text = path
            .to_str()
            .ok_or(SessionWorkingDirectoryError::NonUnicode)?;
        if !path.has_root() {
            return Err(SessionWorkingDirectoryError::Relative);
        }
        Ok(Self(text.to_string()))
    }

    #[must_use]
    pub fn as_path(&self) -> &Path {
        Path::new(&self.0)
    }

    #[must_use]
    pub fn into_inner(self) -> String {
        self.0
    }
}

impl AsRef<str> for SessionWorkingDirectory {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SessionWorkingDirectory {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum SessionWorkingDirectoryError {
    #[error("the path is not valid Unicode")]
    NonUnicode,
    #[error("the path is relative")]
    Relative,
}

/// Selects a supported agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Agent {
    Claude,
    Codex,
}

/// Selects the reasoning effort for one agent session.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SessionEffort {
    Low,
    Medium,
    #[default]
    High,
    XHigh,
    Max,
}

impl SessionEffort {
    pub const ALL: [Self; 5] = [Self::Low, Self::Medium, Self::High, Self::XHigh, Self::Max];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::XHigh => "xhigh",
            Self::Max => "max",
        }
    }
}

impl fmt::Display for SessionEffort {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Names the concrete model passed to the provider.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AgentModel(String);

impl AgentModel {
    #[must_use]
    pub fn into_inner(self) -> String {
        self.0
    }

    /// Wraps a model name this crate knows is valid.
    pub(crate) fn known(name: &'static str) -> Self {
        Self(name.to_string())
    }
}

impl AsRef<str> for AgentModel {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl FromStr for AgentModel {
    type Err = AgentModelError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let value = value.trim();
        if value.is_empty()
            || value.eq_ignore_ascii_case("default")
            || value.chars().any(char::is_control)
        {
            return Err(AgentModelError);
        }
        Ok(Self(value.to_string()))
    }
}

impl fmt::Display for AgentModel {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("must name a concrete model, without control characters; 'default' is not a model")]
pub struct AgentModelError;

impl Agent {
    pub const ALL: [Self; 2] = [Self::Claude, Self::Codex];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
        }
    }
}

impl fmt::Display for Agent {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Identifies one dispatched agent session so its own processes can recognize each other.
#[nutype(
    sanitize(trim),
    validate(with = crate::change::validate_attribution_value, error = crate::change::AttributionValueError),
    derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, AsRef, Display, FromStr)
)]
pub struct SessionId(String);

/// Identifies one setup command's run, so a superseded supervisor cannot overwrite a newer record.
#[nutype(
    sanitize(trim),
    validate(not_empty, len_char_max = 64),
    derive(Debug, Clone, PartialEq, Eq, AsRef, Display, FromStr)
)]
pub struct SessionSetupId(String);

/// Describes a dispatched session to the agent process through [`Self::ENVIRONMENT_VARIABLE`].
///
/// The value is `<session-id>:<agent>:<TASK-ID>[,<TASK-ID>...]`, for example
/// `3f9c2e:claude:PWF-0218`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionLaunchContext {
    pub session_id: SessionId,
    pub agent: Agent,
    pub task_ids: SessionTaskIds,
}

impl SessionLaunchContext {
    pub const ENVIRONMENT_VARIABLE: &str = "PWF_SESSION";
}

impl fmt::Display for SessionLaunchContext {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}:{}:", self.session_id, self.agent)?;
        for (index, task_id) in self.task_ids.iter().enumerate() {
            if index > 0 {
                formatter.write_str(",")?;
            }
            write!(formatter, "{task_id}")?;
        }
        Ok(())
    }
}

/// Reports a session environment value that does not follow the documented format.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("expected <session-id>:<agent>:<TASK-ID>[,<TASK-ID>], received {value:?}")]
pub struct SessionLaunchContextError {
    value: String,
}

impl FromStr for SessionLaunchContext {
    type Err = SessionLaunchContextError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let invalid = || SessionLaunchContextError {
            value: value.to_string(),
        };
        let mut parts = value.trim().splitn(3, ':');
        let (Some(session_id), Some(agent), Some(task_ids)) =
            (parts.next(), parts.next(), parts.next())
        else {
            return Err(invalid());
        };
        let task_ids = task_ids
            .split(',')
            .map(TaskId::try_new)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| invalid())?;
        Ok(Self {
            session_id: SessionId::try_new(session_id).map_err(|_| invalid())?,
            agent: agent.parse().map_err(|_| invalid())?,
            task_ids: SessionTaskIds::try_new(task_ids).map_err(|_| invalid())?,
        })
    }
}

impl FromStr for Agent {
    type Err = AgentError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "claude" => Ok(Self::Claude),
            "codex" => Ok(Self::Codex),
            _ => Err(AgentError),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("must be 'claude' or 'codex'")]
pub struct AgentError;

/// Names a user-configured account of one agent, such as `alt` in `claude:alt`.
#[nutype(
    validate(not_empty, len_char_max = 64, predicate = |value| value.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))),
    derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, AsRef, Display, FromStr),
)]
pub struct AgentAccountName(String);

/// Names the program that runs an agent account: a command on `PATH` or an absolute path.
#[nutype(
    sanitize(trim),
    validate(not_empty, len_char_max = 1024, predicate = |value| is_agent_executable(value)),
    derive(Debug, Clone, PartialEq, Eq, AsRef, Display, FromStr),
)]
pub struct AgentExecutable(String);

fn is_agent_executable(value: &str) -> bool {
    !value.chars().any(char::is_control)
        && (std::path::Path::new(value).is_absolute() || !value.contains(['/', '\\']))
}

/// A configured agent account resolved to the program that runs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentAccount {
    pub name: AgentAccountName,
    pub executable: AgentExecutable,
}

/// Selects an agent and optionally one of its configured accounts, written `agent[:account]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentSelection {
    pub agent: Agent,
    pub account: Option<AgentAccountName>,
}

impl From<Agent> for AgentSelection {
    fn from(agent: Agent) -> Self {
        Self {
            agent,
            account: None,
        }
    }
}

impl FromStr for AgentSelection {
    type Err = AgentSelectionError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let (agent, account) = match value.split_once(':') {
            Some((agent, account)) => (agent, Some(account)),
            None => (value, None),
        };
        Ok(Self {
            agent: agent.parse()?,
            account: account.map(str::parse).transpose()?,
        })
    }
}

impl fmt::Display for AgentSelection {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.agent.as_str())?;
        if let Some(account) = &self.account {
            write!(formatter, ":{account}")?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum AgentSelectionError {
    #[error("{0}, optionally followed by ':ACCOUNT'")]
    Agent(#[from] AgentError),
    #[error(
        "the account after ':' must be 1-64 ASCII letters, digits, hyphens, or underscores: {0}"
    )]
    Account(#[from] AgentAccountNameError),
}

impl FromStr for SessionEffort {
    type Err = SessionEffortError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "low" => Ok(Self::Low),
            "medium" => Ok(Self::Medium),
            "high" => Ok(Self::High),
            "xhigh" => Ok(Self::XHigh),
            "max" => Ok(Self::Max),
            _ => Err(SessionEffortError),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("must be 'low', 'medium', 'high', 'xhigh', or 'max'")]
pub struct SessionEffortError;

#[cfg(test)]
mod tests {
    use super::{
        Agent, AgentExecutable, AgentModel, AgentSelection, PUSHED_PROMPT_CHAR_MAX, PushedPrompt,
        SESSION_TASKS_MAX, SessionLaunchContext, SessionTaskIds, SessionTaskIdsError,
        SessionWorkingDirectory, SessionWorkingDirectoryError,
    };
    use crate::task::TaskId;

    fn foo_task_ids(count: usize) -> Vec<TaskId> {
        (1..=count)
            .map(|number| format!("foo{number}").parse().unwrap())
            .collect()
    }

    #[test]
    fn branch_sorts_compact_ids_and_joins_them_with_hyphens() {
        let task_ids =
            SessionTaskIds::try_new(["PWF-0154".parse().unwrap(), "PWF-0125".parse().unwrap()])
                .unwrap();
        assert_eq!(task_ids.branch().as_ref(), "pwf125-pwf154");
    }

    #[test]
    fn working_directories_must_be_rooted() {
        let directory = SessionWorkingDirectory::try_from_path("/work/foo".as_ref()).unwrap();
        assert_eq!(directory.as_path(), std::path::Path::new("/work/foo"));
        assert_eq!(
            SessionWorkingDirectory::try_from_path("work/foo".as_ref()),
            Err(SessionWorkingDirectoryError::Relative)
        );
    }

    #[cfg(unix)]
    #[test]
    fn working_directories_must_be_unicode() {
        use std::os::unix::ffi::OsStrExt as _;

        let path = std::ffi::OsStr::from_bytes(b"/work/\xff");
        assert_eq!(
            SessionWorkingDirectory::try_from_path(path.as_ref()),
            Err(SessionWorkingDirectoryError::NonUnicode)
        );
    }

    #[test]
    fn launch_context_round_trips_through_its_environment_value() {
        let value = "3f9c2e:claude:PWF-0218,PWF-0219";
        let context: SessionLaunchContext = value.parse().unwrap();
        assert_eq!(context.agent, Agent::Claude);
        assert_eq!(context.task_ids.iter().count(), 2);
        assert_eq!(context.to_string(), value);
        for invalid in [
            "",
            "3f9c2e:claude",
            "3f9c2e:gemini:PWF-0218",
            "bad id:claude:PWF-0218",
            "3f9c2e:claude:PWF-0218,AUX-0001",
        ] {
            assert!(
                invalid.parse::<SessionLaunchContext>().is_err(),
                "{invalid:?}"
            );
        }
    }

    #[test]
    fn agent_selections_name_an_agent_and_an_optional_account() {
        let selection: AgentSelection = "claude:alt".parse().unwrap();
        assert_eq!(selection.agent, Agent::Claude);
        assert_eq!(selection.account.as_ref().map(AsRef::as_ref), Some("alt"));
        assert_eq!(selection.to_string(), "claude:alt");
        assert_eq!(
            "codex".parse::<AgentSelection>().unwrap(),
            AgentSelection::from(Agent::Codex)
        );
        for invalid in [
            "",
            "gemini",
            "gemini:alt",
            "claude:",
            "claude:a:b",
            "claude:a b",
        ] {
            assert!(invalid.parse::<AgentSelection>().is_err(), "{invalid:?}");
        }
    }

    #[test]
    fn agent_executables_are_commands_on_path_or_absolute_paths() {
        for valid in ["claude-alt", " /opt/claude/bin/claude ", "my claude"] {
            assert!(valid.parse::<AgentExecutable>().is_ok(), "{valid:?}");
        }
        for invalid in ["", "  ", "bin/claude", "~/bin/claude", "claude\nalt"] {
            assert!(invalid.parse::<AgentExecutable>().is_err(), "{invalid:?}");
        }
    }

    #[test]
    fn concrete_models_trim_names_and_reject_unresolved_values() {
        for value in ["", "  ", "default", "DEFAULT", "model\nname", "model\0"] {
            assert!(value.parse::<AgentModel>().is_err(), "{value:?}");
        }
        assert_eq!(
            " gpt-5.6 ".parse::<AgentModel>().unwrap().as_ref(),
            "gpt-5.6"
        );
    }

    #[test]
    fn pushed_prompt_trims_outer_whitespace_and_preserves_internal_formatting() {
        let prompt = PushedPrompt::try_new("  first line\n  indented line  ").unwrap();

        assert_eq!(prompt.as_ref(), "first line\n  indented line");
    }

    #[test]
    fn pushed_prompt_rejects_blank_and_oversized_values() {
        assert!(PushedPrompt::try_new(" \n\t ").is_err());
        assert!(PushedPrompt::try_new("é".repeat(PUSHED_PROMPT_CHAR_MAX)).is_ok());
        assert!(PushedPrompt::try_new("é".repeat(PUSHED_PROMPT_CHAR_MAX + 1)).is_err());
    }

    #[test]
    fn session_task_ids_preserve_input_order_and_sort_compound_identity() {
        let ids =
            SessionTaskIds::try_new(["foo23".parse().unwrap(), "foo15".parse().unwrap()]).unwrap();

        assert_eq!(
            ids.iter().map(ToString::to_string).collect::<Vec<_>>(),
            ["FOO-0023", "FOO-0015"]
        );
        assert_eq!(ids.identity().as_ref(), "foo15,foo23");
    }

    #[test]
    fn singleton_session_identity_preserves_the_existing_canonical_task_id() {
        let ids = SessionTaskIds::try_new(["foo15".parse().unwrap()]).unwrap();

        assert_eq!(ids.identity().as_ref(), "FOO-0015");
    }

    #[test]
    fn session_task_ids_reject_invalid_collections() {
        assert!(SessionTaskIds::try_new(Vec::new()).is_err());
        assert!(
            SessionTaskIds::try_new(["foo1".parse().unwrap(), "foo1".parse().unwrap(),]).is_err()
        );
        assert!(
            SessionTaskIds::try_new(["foo1".parse().unwrap(), "bar2".parse().unwrap(),]).is_err()
        );
    }

    #[test]
    fn session_task_ids_take_up_to_eight_tasks() {
        assert_eq!(SESSION_TASKS_MAX, 8);
        assert!(SessionTaskIds::try_new(foo_task_ids(8)).is_ok());
        assert_eq!(
            SessionTaskIds::try_new(foo_task_ids(9)),
            Err(SessionTaskIdsError::TooMany { count: 9, max: 8 })
        );
    }
}
