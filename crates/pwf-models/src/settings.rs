use std::{collections::BTreeMap, str::FromStr};

mod datetime;
mod task_header;
pub use datetime::{DateTimeFormat, DateTimeFormatError};
pub use task_header::{
    TaskHeaderField, TaskHeaderFieldError, TaskHeaderFields, TaskHeaderFieldsError,
};

use crate::{
    project::ProjectId,
    session::{
        Agent, AgentAccount, AgentAccountName, AgentExecutable, AgentModel, PushedPrompt,
        SessionEffort, SessionSnippetId, WorktreeSetupCommand,
    },
    task::{PriorityTier, TaskListLimit, TaskStatus, order::OrderSpec},
};

/// Exact text between a task identifier and title, including surrounding spaces.
#[nutype::nutype(
    validate(len_char_max = 32, predicate = |value| !value.chars().any(char::is_control)),
    default = " :: ",
    derive(Clone, Debug, Default, Eq, PartialEq, AsRef, Display, TryFrom)
)]
pub struct TaskTitleSeparator(String);

/// Maximum ranked task-query results; independent of the task-list page size.
#[nutype::nutype(
    validate(greater = 0, less_or_equal = 100_000),
    default = 5,
    derive(Clone, Copy, Debug, Default, Eq, PartialEq, FromStr)
)]
pub struct TaskQueryLimit(usize);

/// Maximum source lines in an interactive task body; zero keeps the complete body.
#[nutype::nutype(
    default = 0,
    derive(Clone, Copy, Debug, Default, Eq, PartialEq, FromStr)
)]
pub struct TaskBodyLinesMax(usize);

/// Absolute path to a local `OpenAI` API key; the key itself is never a setting.
#[nutype::nutype(
    validate(predicate = |value| std::path::Path::new(value).is_absolute()
        && !value.chars().any(char::is_control)),
    derive(Clone, Debug, Eq, PartialEq, AsRef, Display, FromStr)
)]
pub struct OpenAiApiKeyFile(String);

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TaskSearchBackend {
    Claude { model: AgentModel },
    OpenAiDecisions { api_key_file: OpenAiApiKeyFile },
}

/// An RGB color parsed from the user-settings `#RRGGBB` representation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RgbColor {
    red: u8,
    green: u8,
    blue: u8,
}

impl RgbColor {
    #[must_use]
    pub const fn new(red: u8, green: u8, blue: u8) -> Self {
        Self { red, green, blue }
    }

    #[must_use]
    pub const fn red(self) -> u8 {
        self.red
    }

    #[must_use]
    pub const fn green(self) -> u8 {
        self.green
    }

    #[must_use]
    pub const fn blue(self) -> u8 {
        self.blue
    }
}

impl FromStr for RgbColor {
    type Err = RgbColorError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let bytes = value.as_bytes();
        if bytes.len() != 7 || bytes[0] != b'#' {
            return Err(RgbColorError);
        }

        Ok(Self::new(
            component(bytes[1], bytes[2]).ok_or(RgbColorError)?,
            component(bytes[3], bytes[4]).ok_or(RgbColorError)?,
            component(bytes[5], bytes[6]).ok_or(RgbColorError)?,
        ))
    }
}

fn component(high: u8, low: u8) -> Option<u8> {
    Some(hexadecimal_digit(high)? * 16 + hexadecimal_digit(low)?)
}

fn hexadecimal_digit(value: u8) -> Option<u8> {
    match value {
        b'0'..=b'9' => Some(value - b'0'),
        b'a'..=b'f' => Some(value - b'a' + 10),
        b'A'..=b'F' => Some(value - b'A' + 10),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
#[error("must use `#RRGGBB` with six hexadecimal digits")]
pub struct RgbColorError;

const COLOR_CORNFLOWER_BLUE: RgbColor = RgbColor::new(100, 149, 237);
const COLOR_PINK_RED: RgbColor = RgbColor::new(255, 107, 138);
const COLOR_LIME_GREEN: RgbColor = RgbColor::new(163, 230, 53);
const COLOR_GOLDEN_YELLOW: RgbColor = RgbColor::new(234, 179, 8);
const COLOR_TANGERINE: RgbColor = RgbColor::new(242, 133, 0);

/// Hues that tell task groups apart in list views.
const TASK_GROUP_COLORS: [RgbColor; 6] = [
    RgbColor::new(0x5c, 0xcf, 0xe6),
    RgbColor::new(0xc3, 0xa6, 0xff),
    RgbColor::new(0xf2, 0x8f, 0xad),
    RgbColor::new(0xba, 0xe6, 0x7e),
    RgbColor::new(0x73, 0xd0, 0xff),
    RgbColor::new(0xff, 0xd5, 0x80),
];

/// The display color of a task group, chosen from its full path so it stays the same across
/// runs and list views.
#[must_use]
pub fn task_group_color(path: &str) -> RgbColor {
    let hash = path.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    });
    let index = usize::try_from(hash % TASK_GROUP_COLORS.len() as u64).unwrap_or(0);
    TASK_GROUP_COLORS[index]
}

const fn resolve_color(value: Option<RgbColor>, default: RgbColor) -> RgbColor {
    match value {
        Some(color) => color,
        None => default,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TaskStatusColors {
    active: RgbColor,
    done: RgbColor,
    cancelled: RgbColor,
    backlog: RgbColor,
    running: RgbColor,
}

impl TaskStatusColors {
    #[must_use]
    pub const fn new(
        active: Option<RgbColor>,
        done: Option<RgbColor>,
        cancelled: Option<RgbColor>,
        backlog: Option<RgbColor>,
    ) -> Self {
        Self {
            active: resolve_color(active, COLOR_CORNFLOWER_BLUE),
            done: resolve_color(done, COLOR_LIME_GREEN),
            cancelled: resolve_color(cancelled, COLOR_PINK_RED),
            backlog: resolve_color(backlog, COLOR_GOLDEN_YELLOW),
            running: COLOR_TANGERINE,
        }
    }

    #[must_use]
    pub const fn active(self) -> RgbColor {
        self.active
    }

    #[must_use]
    pub const fn done(self) -> RgbColor {
        self.done
    }

    #[must_use]
    pub const fn cancelled(self) -> RgbColor {
        self.cancelled
    }

    #[must_use]
    pub const fn backlog(self) -> RgbColor {
        self.backlog
    }

    #[must_use]
    pub const fn running(self) -> RgbColor {
        self.running
    }

    #[must_use]
    pub const fn color_by_status(self, status: TaskStatus) -> RgbColor {
        match status {
            TaskStatus::Active => self.active,
            TaskStatus::Done => self.done,
            TaskStatus::Cancelled => self.cancelled,
            TaskStatus::Backlog => self.backlog,
        }
    }
}

impl Default for TaskStatusColors {
    fn default() -> Self {
        Self::new(None, None, None, None)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProjectStatusColors {
    active: RgbColor,
    paused: RgbColor,
}

impl ProjectStatusColors {
    #[must_use]
    pub const fn new(active: Option<RgbColor>, paused: Option<RgbColor>) -> Self {
        Self {
            active: resolve_color(active, COLOR_CORNFLOWER_BLUE),
            paused: resolve_color(paused, COLOR_PINK_RED),
        }
    }

    #[must_use]
    pub const fn active(self) -> RgbColor {
        self.active
    }

    #[must_use]
    pub const fn paused(self) -> RgbColor {
        self.paused
    }
}

impl Default for ProjectStatusColors {
    fn default() -> Self {
        Self::new(None, None)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NoteStatusColors {
    active: RgbColor,
    verified: RgbColor,
}

impl NoteStatusColors {
    #[must_use]
    pub const fn new(active: Option<RgbColor>, verified: Option<RgbColor>) -> Self {
        Self {
            active: resolve_color(active, COLOR_CORNFLOWER_BLUE),
            verified: resolve_color(verified, COLOR_LIME_GREEN),
        }
    }

    #[must_use]
    pub const fn active(self) -> RgbColor {
        self.active
    }

    #[must_use]
    pub const fn verified(self) -> RgbColor {
        self.verified
    }
}

impl Default for NoteStatusColors {
    fn default() -> Self {
        Self::new(None, None)
    }
}

/// How each project prepares the Git worktree that the built-in `w` snippet starts a session in.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct WorktreeSettings {
    setup: BTreeMap<ProjectId, WorktreeSetupCommand>,
}

impl WorktreeSettings {
    #[must_use]
    pub const fn new(setup: BTreeMap<ProjectId, WorktreeSetupCommand>) -> Self {
        Self { setup }
    }

    #[must_use]
    pub fn setup_for(&self, project_id: &ProjectId) -> Option<&WorktreeSetupCommand> {
        self.setup.get(project_id)
    }
}

/// The programs that run each agent's configured accounts.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AgentAccounts {
    claude: BTreeMap<AgentAccountName, AgentExecutable>,
    codex: BTreeMap<AgentAccountName, AgentExecutable>,
}

impl AgentAccounts {
    #[must_use]
    pub const fn new(
        claude: BTreeMap<AgentAccountName, AgentExecutable>,
        codex: BTreeMap<AgentAccountName, AgentExecutable>,
    ) -> Self {
        Self { claude, codex }
    }

    #[must_use]
    pub fn get(&self, agent: Agent, name: &AgentAccountName) -> Option<AgentAccount> {
        self.for_agent(agent)
            .get(name)
            .map(|executable| AgentAccount {
                name: name.clone(),
                executable: executable.clone(),
            })
    }

    pub fn names(&self, agent: Agent) -> impl Iterator<Item = &AgentAccountName> {
        self.for_agent(agent).keys()
    }

    /// Lists one agent's accounts with their programs, in ascending account-name order.
    pub fn programs(
        &self,
        agent: Agent,
    ) -> impl Iterator<Item = (&AgentAccountName, &AgentExecutable)> {
        self.for_agent(agent).iter()
    }

    const fn for_agent(&self, agent: Agent) -> &BTreeMap<AgentAccountName, AgentExecutable> {
        match agent {
            Agent::Claude => &self.claude,
            Agent::Codex => &self.codex,
        }
    }
}

/// Session preferences; an explicit model and account belong to the configured agent.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SessionSettings {
    agent: Agent,
    account: Option<AgentAccount>,
    model: Option<AgentModel>,
    effort: SessionEffort,
    model_efforts: BTreeMap<AgentModel, SessionEffort>,
    accounts: AgentAccounts,
    snippets: BTreeMap<SessionSnippetId, PushedPrompt>,
    worktree: WorktreeSettings,
}

impl SessionSettings {
    #[must_use]
    pub fn new(agent: Agent, model: Option<AgentModel>, effort: SessionEffort) -> Self {
        Self {
            agent,
            account: None,
            model,
            effort,
            model_efforts: BTreeMap::new(),
            accounts: AgentAccounts::default(),
            snippets: BTreeMap::new(),
            worktree: WorktreeSettings::default(),
        }
    }

    /// Adds the configured accounts and the one, if any, that runs the configured agent.
    #[must_use]
    pub fn with_accounts(mut self, accounts: AgentAccounts, account: Option<AgentAccount>) -> Self {
        self.accounts = accounts;
        self.account = account;
        self
    }

    #[must_use]
    pub const fn accounts(&self) -> &AgentAccounts {
        &self.accounts
    }

    #[must_use]
    pub const fn account(&self) -> Option<&AgentAccount> {
        self.account.as_ref()
    }

    #[must_use]
    pub fn with_worktree(mut self, worktree: WorktreeSettings) -> Self {
        self.worktree = worktree;
        self
    }

    #[must_use]
    pub const fn worktree(&self) -> &WorktreeSettings {
        &self.worktree
    }

    #[must_use]
    pub fn with_snippets(mut self, snippets: BTreeMap<SessionSnippetId, PushedPrompt>) -> Self {
        self.snippets = snippets;
        self
    }

    #[must_use]
    pub const fn snippets(&self) -> &BTreeMap<SessionSnippetId, PushedPrompt> {
        &self.snippets
    }

    #[must_use]
    pub const fn agent(&self) -> Agent {
        self.agent
    }

    #[must_use]
    pub const fn model(&self) -> Option<&AgentModel> {
        self.model.as_ref()
    }

    #[must_use]
    pub fn model_for_agent(&self, agent: Agent) -> Option<AgentModel> {
        if agent == self.agent {
            self.model.clone()
        } else {
            None
        }
    }

    /// Returns the effort used when neither the session nor a model-specific default selects one.
    #[must_use]
    pub const fn effort(&self) -> SessionEffort {
        self.effort
    }

    /// Adds default efforts for sessions whose resolved model has exactly one of these names.
    #[must_use]
    pub fn with_model_efforts(
        mut self,
        model_efforts: BTreeMap<AgentModel, SessionEffort>,
    ) -> Self {
        self.model_efforts = model_efforts;
        self
    }

    #[must_use]
    pub const fn model_efforts(&self) -> &BTreeMap<AgentModel, SessionEffort> {
        &self.model_efforts
    }

    /// Returns the default effort for a session running `model`, or the general default when
    /// the model is absent or has no model-specific effort.
    #[must_use]
    pub fn effort_for_model(&self, model: Option<&AgentModel>) -> SessionEffort {
        model
            .and_then(|model| self.model_efforts.get(model))
            .copied()
            .unwrap_or(self.effort)
    }
}

impl Default for SessionSettings {
    fn default() -> Self {
        Self::new(Agent::Codex, None, SessionEffort::High)
    }
}

/// Immutable, validated user settings used by application operations.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UserSettings {
    task_status_colors: TaskStatusColors,
    project_status_colors: ProjectStatusColors,
    note_status_colors: NoteStatusColors,
    default_priority: PriorityTier,
    default_sort_order: OrderSpec,
    datetime_format: DateTimeFormat,
    default_list_page_size: TaskListLimit,
    default_query_limit: TaskQueryLimit,
    task_body_lines_max: TaskBodyLinesMax,
    task_title_separator: TaskTitleSeparator,
    task_header_fields: TaskHeaderFields,
    session: SessionSettings,
    search_backend: Option<TaskSearchBackend>,
    grouping_model: AgentModel,
}

impl UserSettings {
    /// The Claude model that proposes task groups when `grouping_model` is unset.
    pub const GROUPING_MODEL_DEFAULT: &str = "claude-haiku-5-5";

    #[must_use]
    pub fn new(
        task_status_colors: TaskStatusColors,
        project_status_colors: ProjectStatusColors,
        note_status_colors: NoteStatusColors,
        default_priority: PriorityTier,
        default_sort_order: OrderSpec,
    ) -> Self {
        Self {
            task_status_colors,
            project_status_colors,
            note_status_colors,
            default_priority,
            default_sort_order,
            datetime_format: DateTimeFormat::default(),
            default_list_page_size: TaskListLimit::default(),
            default_query_limit: TaskQueryLimit::default(),
            task_body_lines_max: TaskBodyLinesMax::default(),
            task_title_separator: TaskTitleSeparator::default(),
            task_header_fields: TaskHeaderFields::default(),
            session: SessionSettings::default(),
            search_backend: None,
            grouping_model: AgentModel::known(Self::GROUPING_MODEL_DEFAULT),
        }
    }

    /// Proposes task groups and fold choices with this Claude model.
    #[must_use]
    pub fn with_grouping_model(mut self, model: AgentModel) -> Self {
        self.grouping_model = model;
        self
    }

    #[must_use]
    pub const fn grouping_model(&self) -> &AgentModel {
        &self.grouping_model
    }

    /// Ranks text search results with this backend; `None` ranks them locally.
    #[must_use]
    pub fn with_search_backend(mut self, backend: Option<TaskSearchBackend>) -> Self {
        self.search_backend = backend;
        self
    }

    #[must_use]
    pub const fn search_backend(&self) -> Option<&TaskSearchBackend> {
        self.search_backend.as_ref()
    }

    #[must_use]
    pub fn with_session(mut self, session: SessionSettings) -> Self {
        self.session = session;
        self
    }

    #[must_use]
    pub const fn session(&self) -> &SessionSettings {
        &self.session
    }

    #[must_use]
    pub const fn with_default_list_page_size(mut self, size: TaskListLimit) -> Self {
        self.default_list_page_size = size;
        self
    }

    #[must_use]
    pub const fn default_list_page_size(&self) -> TaskListLimit {
        self.default_list_page_size
    }

    #[must_use]
    pub fn with_default_query_limit(mut self, limit: TaskQueryLimit) -> Self {
        self.default_query_limit = limit;
        self
    }

    #[must_use]
    pub const fn default_query_limit(&self) -> TaskQueryLimit {
        self.default_query_limit
    }

    #[must_use]
    pub fn with_task_body_lines_max(mut self, lines: TaskBodyLinesMax) -> Self {
        self.task_body_lines_max = lines;
        self
    }

    #[must_use]
    pub const fn task_body_lines_max(&self) -> TaskBodyLinesMax {
        self.task_body_lines_max
    }

    #[must_use]
    pub fn with_task_header_fields(mut self, fields: TaskHeaderFields) -> Self {
        self.task_header_fields = fields;
        self
    }

    #[must_use]
    pub const fn task_header_fields(&self) -> &TaskHeaderFields {
        &self.task_header_fields
    }

    #[must_use]
    pub fn with_task_title_separator(mut self, separator: TaskTitleSeparator) -> Self {
        self.task_title_separator = separator;
        self
    }

    #[must_use]
    pub const fn task_title_separator(&self) -> &TaskTitleSeparator {
        &self.task_title_separator
    }

    #[must_use]
    pub fn with_datetime_format(mut self, format: DateTimeFormat) -> Self {
        self.datetime_format = format;
        self
    }

    #[must_use]
    pub const fn datetime_format(&self) -> &DateTimeFormat {
        &self.datetime_format
    }

    #[must_use]
    pub const fn task_status_colors(&self) -> TaskStatusColors {
        self.task_status_colors
    }

    #[must_use]
    pub const fn with_task_running_color(mut self, color: RgbColor) -> Self {
        self.task_status_colors.running = color;
        self
    }

    #[must_use]
    pub const fn project_status_colors(&self) -> ProjectStatusColors {
        self.project_status_colors
    }

    #[must_use]
    pub const fn note_status_colors(&self) -> NoteStatusColors {
        self.note_status_colors
    }

    #[must_use]
    pub const fn default_priority(&self) -> PriorityTier {
        self.default_priority
    }

    #[must_use]
    pub const fn default_sort_order(&self) -> OrderSpec {
        self.default_sort_order
    }
}

impl Default for UserSettings {
    fn default() -> Self {
        Self::new(
            TaskStatusColors::default(),
            ProjectStatusColors::default(),
            NoteStatusColors::default(),
            PriorityTier::Medium,
            OrderSpec::default(),
        )
    }
}

#[cfg(test)]
mod tests {
    use std::str::FromStr as _;

    use super::{
        NoteStatusColors, ProjectStatusColors, RgbColor, TASK_GROUP_COLORS, TaskStatusColors,
        UserSettings, task_group_color,
    };
    use crate::task::{PriorityTier, order::OrderSpec};

    #[test]
    fn rgb_color_accepts_exact_six_digit_hexadecimal_values() {
        let color = RgbColor::from_str("#1a2B3c").unwrap();

        assert_eq!(color.red(), 0x1a);
        assert_eq!(color.green(), 0x2b);
        assert_eq!(color.blue(), 0x3c);
    }

    #[test]
    fn rgb_color_rejects_values_outside_the_configured_representation() {
        for value in ["000000", "#000", "#00000000", "#gg0000", "#00ff0é"] {
            assert!(RgbColor::from_str(value).is_err(), "accepted {value:?}");
        }
    }

    #[test]
    fn user_settings_resolve_missing_colors_at_construction() {
        let active = RgbColor::from_str("#ff8700").unwrap();
        let colors = TaskStatusColors::new(Some(active), None, None, None);
        let settings = UserSettings::new(
            colors,
            ProjectStatusColors::default(),
            NoteStatusColors::default(),
            PriorityTier::Medium,
            OrderSpec::default(),
        );

        assert_eq!(settings.task_status_colors().active(), active);
        assert_eq!(
            settings.task_status_colors().done(),
            RgbColor::new(163, 230, 53)
        );
        assert_eq!(
            settings.task_status_colors().cancelled(),
            RgbColor::new(255, 107, 138)
        );

        let defaults = UserSettings::default();
        let blue = RgbColor::new(100, 149, 237);
        let green = RgbColor::new(163, 230, 53);
        let red = RgbColor::new(255, 107, 138);
        assert_eq!(defaults.task_status_colors().active(), blue);
        assert_eq!(defaults.task_status_colors().done(), green);
        assert_eq!(defaults.task_status_colors().cancelled(), red);
        assert_eq!(
            defaults.task_status_colors().backlog(),
            RgbColor::new(234, 179, 8)
        );
        assert_eq!(defaults.project_status_colors().active(), blue);
        assert_eq!(defaults.project_status_colors().paused(), red);
        assert_eq!(defaults.note_status_colors().active(), blue);
        assert_eq!(defaults.note_status_colors().verified(), green);
    }

    #[test]
    fn task_group_colors_follow_the_path_and_differ_between_paths() {
        assert_eq!(
            task_group_color("release_prep"),
            task_group_color("release_prep")
        );
        let colors =
            ["release_prep", "release_prep/docs", "onboarding", "docs"].map(task_group_color);
        assert!(colors.iter().all(|color| TASK_GROUP_COLORS.contains(color)));
        assert!(colors.iter().any(|color| *color != colors[0]));
    }
}
