//! TOML-backed user settings used by the server process root.

use std::{collections::BTreeMap, path::PathBuf, str::FromStr as _};

use pwf_application::{
    ports::user_settings::{
        TaskBodyPresetReader, UserSettingsConfigurationError, UserSettingsLoadError,
        UserSettingsReader,
    },
    task::body_presets::{
        MarkerSectionDefinition, MarkerSectionDefinitionError, MarkerSectionHeadingLevel,
        MarkerSectionHeadingLevelError, MarkerSectionItemStyle, TaskBodyPreset,
        TaskBodyPresetError, TaskBodyPresets, TaskBodyPresetsError,
    },
};
use pwf_models::{
    project::ProjectId,
    session::{
        Agent, AgentAccountName, AgentAccountNameError, AgentExecutable, AgentExecutableError,
        AgentModel, AgentModelError, AgentSelection, AgentSelectionError, PushedPrompt,
        PushedPromptError, SessionEffort, SessionEffortError, SessionSnippetId,
        SessionSnippetIdError, WorktreeSetupCommand, WorktreeSetupCommandError,
    },
    settings::{
        AgentAccounts, NoteStatusColors, OpenAiApiKeyFileError, ProjectStatusColors, RgbColor,
        RgbColorError, SessionSettings, TaskHeaderFieldError, TaskHeaderFields,
        TaskHeaderFieldsError, TaskSearchBackend, TaskStatusColors, TaskTitleSeparator,
        TaskTitleSeparatorError, UserSettings, WorktreeSettings,
    },
    task::{
        PriorityTier, PriorityTierError, TaskListLimit, TaskListLimitError,
        order::{OrderSpec, OrderSpecError},
    },
};
use serde::Deserialize;

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct UserSettingsDocument {
    colors: ColorsDocument,
    default_list_page_size: Option<usize>,
    default_query_limit: Option<usize>,
    task_body_lines_max: Option<usize>,
    default_priority: Option<String>,
    default_sort_order: Option<String>,
    datetime_format: Option<String>,
    task_header_fields: Option<Vec<String>>,
    task_body: TaskBodyDocument,
    search: SearchDocument,
    grouping_model: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct SearchDocument {
    provider: Option<SearchProviderDocument>,
    model: Option<String>,
    api_key_file: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum SearchProviderDocument {
    Claude,
    #[serde(rename = "openai-decisions")]
    OpenAiDecisions,
}

impl SearchDocument {
    fn into_backend(self) -> Result<Option<TaskSearchBackend>, UserSettingsDocumentError> {
        match (self.provider, self.model, self.api_key_file) {
            (None, None, None) => Ok(None),
            (None | Some(SearchProviderDocument::Claude), Some(model), None) => {
                Ok(Some(TaskSearchBackend::Claude {
                    model: model
                        .parse()
                        .map_err(UserSettingsDocumentError::SearchModel)?,
                }))
            }
            (Some(SearchProviderDocument::OpenAiDecisions), None, Some(api_key_file)) => {
                Ok(Some(TaskSearchBackend::OpenAiDecisions {
                    api_key_file: api_key_file
                        .parse()
                        .map_err(UserSettingsDocumentError::SearchApiKeyFile)?,
                }))
            }
            _ => Err(UserSettingsDocumentError::SearchConfiguration),
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RunningDocument {
    color: Option<String>,
}

impl RunningDocument {
    fn parse(bytes: Vec<u8>) -> Result<Option<RgbColor>, UserSettingsDocumentError> {
        let document: Self = parse_document(bytes)?;
        configured_color("color", document.color)
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct SessionDocument {
    agent: Option<String>,
    model: Option<String>,
    effort: Option<String>,
    model_efforts: BTreeMap<String, String>,
    accounts: AccountsDocument,
    snippets: BTreeMap<String, String>,
    worktree: WorktreeDocument,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct AccountsDocument {
    claude: BTreeMap<String, String>,
    codex: BTreeMap<String, String>,
}

impl AccountsDocument {
    fn parse(self) -> Result<AgentAccounts, UserSettingsDocumentError> {
        Ok(AgentAccounts::new(
            parse_accounts(Agent::Claude, self.claude)?,
            parse_accounts(Agent::Codex, self.codex)?,
        ))
    }
}

fn parse_accounts(
    agent: Agent,
    accounts: BTreeMap<String, String>,
) -> Result<BTreeMap<AgentAccountName, AgentExecutable>, UserSettingsDocumentError> {
    accounts
        .into_iter()
        .map(|(name, executable)| {
            let name = name.parse::<AgentAccountName>().map_err(|source| {
                UserSettingsDocumentError::AccountName {
                    agent,
                    name,
                    source,
                }
            })?;
            let executable = executable.parse::<AgentExecutable>().map_err(|source| {
                UserSettingsDocumentError::AccountExecutable {
                    agent,
                    name: name.clone(),
                    source,
                }
            })?;
            Ok((name, executable))
        })
        .collect()
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct WorktreeDocument {
    setup: BTreeMap<String, String>,
}

impl WorktreeDocument {
    fn parse(self) -> Result<WorktreeSettings, UserSettingsDocumentError> {
        let setup = self
            .setup
            .into_iter()
            .map(|(project, command)| {
                let project_id = ProjectId::try_new(&project)
                    .map_err(|_| UserSettingsDocumentError::WorktreeSetupProject { project })?;
                let command = WorktreeSetupCommand::try_new(command).map_err(|source| {
                    UserSettingsDocumentError::WorktreeSetupCommand {
                        project_id: project_id.clone(),
                        source,
                    }
                })?;
                Ok((project_id, command))
            })
            .collect::<Result<_, UserSettingsDocumentError>>()?;
        Ok(WorktreeSettings::new(setup))
    }
}

fn parse_model_efforts(
    model_efforts: BTreeMap<String, String>,
) -> Result<BTreeMap<AgentModel, SessionEffort>, UserSettingsDocumentError> {
    let mut parsed = BTreeMap::new();
    for (model_key, effort) in model_efforts {
        let model = model_key.parse::<AgentModel>().map_err(|source| {
            UserSettingsDocumentError::SessionModelEffortModel {
                model: model_key.clone(),
                source,
            }
        })?;
        let effort = effort.parse::<SessionEffort>().map_err(|source| {
            UserSettingsDocumentError::SessionModelEffort {
                model: model.clone(),
                source,
            }
        })?;
        if parsed.insert(model.clone(), effort).is_some() {
            return Err(UserSettingsDocumentError::SessionModelEffortDuplicate { model });
        }
    }
    Ok(parsed)
}

impl SessionDocument {
    fn parse(bytes: Vec<u8>) -> Result<SessionSettings, UserSettingsDocumentError> {
        let document: Self = parse_document(bytes)?;
        let selection = document
            .agent
            .map(|value| value.parse::<AgentSelection>())
            .transpose()
            .map_err(UserSettingsDocumentError::SessionAgent)?
            .unwrap_or_else(|| Agent::Codex.into());
        let accounts = document.accounts.parse()?;
        let account = selection
            .account
            .as_ref()
            .map(|name| {
                accounts.get(selection.agent, name).ok_or_else(|| {
                    UserSettingsDocumentError::SessionAccount {
                        selection: selection.clone(),
                    }
                })
            })
            .transpose()?;
        let model = document
            .model
            .map(|value| value.parse())
            .transpose()
            .map_err(UserSettingsDocumentError::SessionModel)?;
        let effort = document
            .effort
            .map(|value| value.parse())
            .transpose()
            .map_err(UserSettingsDocumentError::SessionEffort)?
            .unwrap_or_default();
        let snippets = document
            .snippets
            .into_iter()
            .map(|(id, text)| {
                let id = id
                    .parse::<SessionSnippetId>()
                    .map_err(|source| UserSettingsDocumentError::SessionSnippetId { id, source })?;
                if id.is_worktree() {
                    return Err(UserSettingsDocumentError::SessionSnippetBuiltIn { id });
                }
                let text = PushedPrompt::try_new(text).map_err(|source| {
                    UserSettingsDocumentError::SessionSnippetText {
                        id: id.clone(),
                        source,
                    }
                })?;
                Ok((id, text))
            })
            .collect::<Result<_, UserSettingsDocumentError>>()?;
        let model_efforts = parse_model_efforts(document.model_efforts)?;
        Ok(SessionSettings::new(selection.agent, model, effort)
            .with_model_efforts(model_efforts)
            .with_accounts(accounts, account)
            .with_snippets(snippets)
            .with_worktree(document.worktree.parse()?))
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct TitlesDocument {
    task: TaskTitleDocument,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct TaskTitleDocument {
    separator: Option<String>,
}

fn parse_document<T>(bytes: Vec<u8>) -> Result<T, UserSettingsDocumentError>
where
    T: serde::de::DeserializeOwned,
{
    let source = String::from_utf8(bytes)?;
    toml::from_str(&source).map_err(UserSettingsDocumentError::TomlSchema)
}

impl TitlesDocument {
    fn parse(bytes: Vec<u8>) -> Result<TaskTitleSeparator, UserSettingsDocumentError> {
        let document: Self = parse_document(bytes)?;
        document
            .task
            .separator
            .map(TaskTitleSeparator::try_new)
            .transpose()
            .map_err(UserSettingsDocumentError::TitleSeparator)
            .map(Option::unwrap_or_default)
    }
}

impl UserSettingsDocument {
    fn parse(bytes: Vec<u8>) -> Result<Self, UserSettingsDocumentError> {
        parse_document(bytes)
    }

    fn into_validated(
        mut self,
    ) -> Result<(UserSettings, TaskBodyPresets), UserSettingsDocumentError> {
        let task_body = std::mem::take(&mut self.task_body).into_presets()?;
        Ok((self.into_settings()?, task_body))
    }

    fn into_settings(self) -> Result<UserSettings, UserSettingsDocumentError> {
        let default_query_limit = self
            .default_query_limit
            .map(pwf_models::settings::TaskQueryLimit::try_new)
            .transpose()
            .map_err(UserSettingsDocumentError::QueryLimit)?
            .unwrap_or_default();
        let default_list_page_size = self
            .default_list_page_size
            .map(TaskListLimit::try_new)
            .transpose()
            .map_err(UserSettingsDocumentError::ListPageSize)?
            .unwrap_or_default();
        let default_priority = self
            .default_priority
            .map(|value| value.parse::<PriorityTier>())
            .transpose()
            .map_err(UserSettingsDocumentError::Priority)?
            .unwrap_or(PriorityTier::Medium);
        let default_sort_order = self
            .default_sort_order
            .map(|value| value.parse::<OrderSpec>())
            .transpose()
            .map_err(UserSettingsDocumentError::Order)?
            .unwrap_or_default();
        let datetime_format = self
            .datetime_format
            .map(|value| value.parse::<pwf_models::settings::DateTimeFormat>())
            .transpose()
            .map_err(UserSettingsDocumentError::DateTimeFormat)?
            .unwrap_or_default();
        let search_backend = self.search.into_backend()?;
        let grouping_model = self
            .grouping_model
            .map(|value| value.parse())
            .transpose()
            .map_err(UserSettingsDocumentError::GroupingModel)?;
        let settings = UserSettings::new(
            TaskStatusColors::new(
                configured_color("colors.task.active", self.colors.task.active)?,
                configured_color("colors.task.done", self.colors.task.done)?,
                configured_color("colors.task.cancelled", self.colors.task.cancelled)?,
                configured_color("colors.task.backlog", self.colors.task.backlog)?,
            ),
            ProjectStatusColors::new(
                configured_color("colors.project.active", self.colors.project.active)?,
                configured_color("colors.project.paused", self.colors.project.paused)?,
            ),
            NoteStatusColors::new(
                configured_color("colors.note.active", self.colors.note.active)?,
                configured_color("colors.note.verified", self.colors.note.verified)?,
            ),
            default_priority,
            default_sort_order,
        )
        .with_task_running_color(
            configured_color("colors.task.running", self.colors.task.running)?
                .unwrap_or_else(|| TaskStatusColors::default().running()),
        )
        .with_task_header_fields(
            self.task_header_fields
                .map(|fields| {
                    let fields = fields
                        .into_iter()
                        .map(|field| field.parse())
                        .collect::<Result<Vec<_>, _>>()
                        .map_err(UserSettingsDocumentError::TaskHeaderField)?;
                    TaskHeaderFields::try_new(fields)
                        .map_err(UserSettingsDocumentError::TaskHeaderFields)
                })
                .transpose()?
                .unwrap_or_default(),
        )
        .with_datetime_format(datetime_format)
        .with_default_list_page_size(default_list_page_size)
        .with_default_query_limit(default_query_limit)
        .with_task_body_lines_max(pwf_models::settings::TaskBodyLinesMax::new(
            self.task_body_lines_max.unwrap_or_default(),
        ))
        .with_search_backend(search_backend);
        Ok(match grouping_model {
            Some(model) => settings.with_grouping_model(model),
            None => settings,
        })
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct ColorsDocument {
    task: TaskStatusColorsDocument,
    project: ProjectStatusColorsDocument,
    note: NoteStatusColorsDocument,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct ProjectStatusColorsDocument {
    active: Option<String>,
    paused: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct NoteStatusColorsDocument {
    active: Option<String>,
    verified: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct TaskStatusColorsDocument {
    active: Option<String>,
    done: Option<String>,
    cancelled: Option<String>,
    backlog: Option<String>,
    running: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct TaskBodyDocument {
    preset: Option<String>,
    projects: BTreeMap<String, String>,
    presets: BTreeMap<String, TaskBodyPresetDocument>,
}

impl TaskBodyDocument {
    fn into_presets(self) -> Result<TaskBodyPresets, UserSettingsDocumentError> {
        let user_presets = self
            .presets
            .into_iter()
            .map(|(name, preset)| preset.into_preset(name))
            .collect::<Result<Vec<_>, _>>()?;
        let project_presets = self
            .projects
            .into_iter()
            .map(|(project_id, preset)| {
                ProjectId::try_new(&project_id)
                    .map(|id| (id, preset))
                    .map_err(|_| UserSettingsDocumentError::TaskBodyProject { project_id })
            })
            .collect::<Result<Vec<_>, _>>()?;
        TaskBodyPresets::try_new(user_presets, self.preset.as_deref(), project_presets)
            .map_err(UserSettingsDocumentError::TaskBodyPresets)
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TaskBodyPresetDocument {
    sections: Vec<TaskBodySectionDocument>,
}

impl TaskBodyPresetDocument {
    fn into_preset(self, name: String) -> Result<TaskBodyPreset, UserSettingsDocumentError> {
        let sections = self
            .sections
            .into_iter()
            .enumerate()
            .map(|(index, section)| {
                section.into_definition().map_err(|source| {
                    UserSettingsDocumentError::TaskBodySection {
                        preset: name.clone(),
                        index,
                        source,
                    }
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        TaskBodyPreset::try_new(name, sections).map_err(UserSettingsDocumentError::TaskBodyPreset)
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TaskBodySectionDocument {
    marker: String,
    title: String,
    #[serde(default = "default_task_body_heading_level")]
    level: u8,
    #[serde(default)]
    items: TaskBodyItemStyleDocument,
}

const fn default_task_body_heading_level() -> u8 {
    2
}

impl TaskBodySectionDocument {
    fn into_definition(self) -> Result<MarkerSectionDefinition, TaskBodySectionError> {
        let heading_level = MarkerSectionHeadingLevel::try_new(self.level)?;
        let item_style = match self.items {
            TaskBodyItemStyleDocument::Bullet => MarkerSectionItemStyle::Bullet,
            TaskBodyItemStyleDocument::Numbered => MarkerSectionItemStyle::Numbered,
            TaskBodyItemStyleDocument::Paragraph => MarkerSectionItemStyle::Paragraph,
        };
        Ok(MarkerSectionDefinition::try_new(
            self.marker,
            self.title,
            heading_level,
            item_style,
        )?)
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
enum TaskBodyItemStyleDocument {
    #[default]
    Bullet,
    Numbered,
    Paragraph,
}

#[derive(Debug, thiserror::Error)]
enum TaskBodySectionError {
    #[error(transparent)]
    HeadingLevel(#[from] MarkerSectionHeadingLevelError),
    #[error(transparent)]
    Definition(#[from] MarkerSectionDefinitionError),
}

fn configured_color(
    key: &'static str,
    value: Option<String>,
) -> Result<Option<RgbColor>, UserSettingsDocumentError> {
    value
        .map(|value| {
            RgbColor::from_str(&value)
                .map_err(|source| UserSettingsDocumentError::Color { key, source })
        })
        .transpose()
}

#[derive(Debug, thiserror::Error)]
enum UserSettingsDocumentError {
    #[error("`worktree.setup.{project}` does not name a valid project ID")]
    WorktreeSetupProject { project: String },
    #[error("`worktree.setup.{project_id}` has an invalid command: {source}")]
    WorktreeSetupCommand {
        project_id: ProjectId,
        #[source]
        source: WorktreeSetupCommandError,
    },
    #[error("`snippets.{id}` is built in and starts sessions in their Git worktree; remove it")]
    SessionSnippetBuiltIn { id: SessionSnippetId },
    #[error("`snippets.{id}` has an invalid identifier: {source}")]
    SessionSnippetId {
        id: String,
        #[source]
        source: SessionSnippetIdError,
    },
    #[error("`snippets.{id}` has invalid text: {source}")]
    SessionSnippetText {
        id: SessionSnippetId,
        #[source]
        source: PushedPromptError,
    },
    #[error("`agent` is invalid: {0}")]
    SessionAgent(#[source] AgentSelectionError),
    #[error("`agent = \"{selection}\"` names an account missing from `[accounts.{}]`", selection.agent)]
    SessionAccount { selection: AgentSelection },
    #[error("`accounts.{agent}.{name}` has an invalid account name: {source}")]
    AccountName {
        agent: Agent,
        name: String,
        #[source]
        source: AgentAccountNameError,
    },
    #[error(
        "`accounts.{agent}.{name}` must name a command on PATH or an absolute path, without control characters: {source}"
    )]
    AccountExecutable {
        agent: Agent,
        name: AgentAccountName,
        #[source]
        source: AgentExecutableError,
    },
    #[error("`model` is invalid: {0}")]
    SessionModel(#[source] AgentModelError),
    #[error("`search.model` is invalid: {0}")]
    SearchModel(#[source] AgentModelError),
    #[error("`search.api_key_file` must be an absolute path without control characters: {0}")]
    SearchApiKeyFile(#[source] OpenAiApiKeyFileError),
    #[error(
        "`search` requires a Claude `model`, or `provider = \"openai-decisions\"` with `api_key_file`; provider fields cannot be mixed"
    )]
    SearchConfiguration,
    #[error("`grouping_model` is invalid: {0}")]
    GroupingModel(#[source] AgentModelError),
    #[error("`effort` is invalid: {0}")]
    SessionEffort(#[source] SessionEffortError),
    #[error("`model_efforts` key {model:?} is invalid: {source}")]
    SessionModelEffortModel {
        model: String,
        #[source]
        source: AgentModelError,
    },
    #[error("`model_efforts.{model}` is invalid: {source}")]
    SessionModelEffort {
        model: AgentModel,
        #[source]
        source: SessionEffortError,
    },
    #[error("`model_efforts` names model `{model}` more than once after trimming")]
    SessionModelEffortDuplicate { model: AgentModel },
    #[error("invalid task_header_fields: {0}")]
    TaskHeaderField(TaskHeaderFieldError),
    #[error("invalid task_header_fields: {0}")]
    TaskHeaderFields(TaskHeaderFieldsError),
    #[error("`task.separator` is invalid: {0}")]
    TitleSeparator(#[source] TaskTitleSeparatorError),
    #[error("`default_list_page_size` is invalid: {0}")]
    ListPageSize(#[source] TaskListLimitError),
    #[error("`default_query_limit` is invalid: {0}")]
    QueryLimit(#[source] pwf_models::settings::TaskQueryLimitError),
    #[error(transparent)]
    DateTimeFormat(pwf_models::settings::DateTimeFormatError),
    #[error("`default_priority` is invalid: {0}")]
    Priority(#[source] PriorityTierError),
    #[error("`default_sort_order` is invalid: {0}")]
    Order(#[source] OrderSpecError),
    #[error("user settings are not UTF-8: {0}")]
    Encoding(#[from] std::string::FromUtf8Error),
    #[error("user settings TOML schema is invalid: {0}")]
    TomlSchema(#[source] toml::de::Error),
    #[error("`{key}` is invalid: {source}")]
    Color {
        key: &'static str,
        #[source]
        source: RgbColorError,
    },
    #[error("`task_body.presets.{preset}.sections[{index}]` is invalid: {source}")]
    TaskBodySection {
        preset: String,
        index: usize,
        #[source]
        source: TaskBodySectionError,
    },
    #[error(transparent)]
    TaskBodyPreset(TaskBodyPresetError),
    #[error(
        "`task_body.projects` key must be a project ID with two to four ASCII letters: {project_id:?}"
    )]
    TaskBodyProject { project_id: String },
    #[error("`task_body` is invalid: {0}")]
    TaskBodyPresets(#[source] TaskBodyPresetsError),
}

/// TOML-backed user settings for one resolved configuration path.
#[derive(Clone, Debug)]
pub struct TomlSettingsStore {
    path: Option<PathBuf>,
}

impl TomlSettingsStore {
    #[must_use]
    pub const fn new(path: Option<PathBuf>) -> Self {
        Self { path }
    }

    #[must_use]
    pub fn from_environment() -> Self {
        Self::new(config_path())
    }
}

#[must_use]
pub fn config_path() -> Option<PathBuf> {
    directories::BaseDirs::new()
        .map(|directories| directories.config_dir().join("pwf").join("config.toml"))
}

impl TomlSettingsStore {
    /// Validates the whole document so every settings consumer sees the same accepted file.
    fn load_validated(&self) -> Result<(UserSettings, TaskBodyPresets), UserSettingsLoadError> {
        let Some(path) = self.path.as_deref() else {
            return default_settings();
        };
        let bytes = read_settings(path)?;
        let (settings, task_body) = UserSettingsDocument::parse(bytes)
            .and_then(UserSettingsDocument::into_validated)
            .map_err(|source| {
                UserSettingsConfigurationError::new(path.to_path_buf(), anyhow::Error::new(source))
            })?;
        let running_path = path.with_file_name("running.toml");
        let running = RunningDocument::parse(read_settings(&running_path)?).map_err(|source| {
            UserSettingsConfigurationError::new(running_path, anyhow::Error::new(source))
        })?;
        let settings = match running {
            Some(color) => settings.with_task_running_color(color),
            None => settings,
        };
        let titles_path = path.with_file_name("titles.toml");
        let separator = TitlesDocument::parse(read_settings(&titles_path)?).map_err(|source| {
            UserSettingsConfigurationError::new(titles_path, anyhow::Error::new(source))
        })?;
        let session_path = path.with_file_name("session.toml");
        let session = SessionDocument::parse(read_settings(&session_path)?).map_err(|source| {
            UserSettingsConfigurationError::new(session_path, anyhow::Error::new(source))
        })?;
        Ok((
            settings
                .with_task_title_separator(separator)
                .with_session(session),
            task_body,
        ))
    }
}

fn read_settings(path: &std::path::Path) -> Result<Vec<u8>, UserSettingsLoadError> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(bytes),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(anyhow::Error::new(error)
            .context(format!("reading user settings {}", path.display()))
            .into()),
    }
}

fn default_settings() -> Result<(UserSettings, TaskBodyPresets), UserSettingsLoadError> {
    let task_body = TaskBodyPresets::try_new(Vec::new(), None, Vec::new()).map_err(|error| {
        anyhow::Error::new(error).context("building built-in task body presets")
    })?;
    Ok((UserSettings::default(), task_body))
}

impl UserSettingsReader for TomlSettingsStore {
    fn load(&self) -> Result<UserSettings, UserSettingsLoadError> {
        self.load_validated().map(|(settings, _)| settings)
    }
}

impl TaskBodyPresetReader for TomlSettingsStore {
    fn load_task_body_presets(&self) -> Result<TaskBodyPresets, UserSettingsLoadError> {
        self.load_validated().map(|(_, task_body)| task_body)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use pwf_application::{
        ports::user_settings::{TaskBodyPresetReader, UserSettingsLoadError, UserSettingsReader},
        task::body_presets::MarkerSectionItemStyle,
    };
    use pwf_models::{
        project::ProjectId,
        settings::{RgbColor, TaskSearchBackend, UserSettings},
    };

    use super::TomlSettingsStore;

    #[test]
    fn running_color_reloads_and_companion_overrides_main_config() {
        let directory = tempfile::tempdir().unwrap();
        let main = directory.path().join("config.toml");
        let companion = directory.path().join("running.toml");
        let store = TomlSettingsStore::new(Some(main.clone()));
        assert_eq!(
            store.load().unwrap().task_status_colors().running(),
            RgbColor::new(242, 133, 0)
        );
        fs::write(&companion, "color = '#010203'").unwrap();
        assert_eq!(
            store.load().unwrap().task_status_colors().running(),
            RgbColor::new(1, 2, 3)
        );
        fs::write(
            &main,
            "[colors.task]\nrunning = '#040506'\nactive = '#070809'",
        )
        .unwrap();
        let colors = store.load().unwrap().task_status_colors();
        assert_eq!(colors.running(), RgbColor::new(1, 2, 3));
        assert_eq!(colors.active(), RgbColor::new(7, 8, 9));
        fs::write(&companion, "").unwrap();
        assert_eq!(
            store.load().unwrap().task_status_colors().running(),
            RgbColor::new(4, 5, 6)
        );
        for source in [
            "color = '#fff'",
            "color = 3",
            "unknown = true",
            "invalid toml",
        ] {
            fs::write(&companion, source).unwrap();
            let error = store.load().unwrap_err().to_string();
            assert!(error.contains("running.toml"), "{source}: {error}");
            assert!(store.load_task_body_presets().is_err());
        }
    }

    #[test]
    fn session_settings_reload_without_the_main_config_and_resolve_missing_values() {
        use pwf_models::session::{Agent, SessionEffort};
        let directory = tempfile::tempdir().unwrap();
        let store = TomlSettingsStore::new(Some(directory.path().join("config.toml")));
        let path = directory.path().join("session.toml");
        assert_eq!(store.load().unwrap(), UserSettings::default());
        for (source, agent, model, effort) in [
            (
                "agent = 'claude'\nmodel = 'opus'\neffort = 'xhigh'",
                Agent::Claude,
                Some("opus"),
                SessionEffort::XHigh,
            ),
            ("agent = 'claude'", Agent::Claude, None, SessionEffort::High),
            (
                "model = 'custom-model'\neffort = 'low'",
                Agent::Codex,
                Some("custom-model"),
                SessionEffort::Low,
            ),
            ("", Agent::Codex, None, SessionEffort::High),
        ] {
            fs::write(&path, source).unwrap();
            let settings = store.load().unwrap();
            assert_eq!(settings.session().agent(), agent);
            assert_eq!(settings.session().model().map(AsRef::as_ref), model);
            assert_eq!(settings.session().effort(), effort);
        }
    }

    #[test]
    fn session_model_efforts_key_exact_model_names_and_reject_invalid_entries() {
        use pwf_models::session::SessionEffort;
        let directory = tempfile::tempdir().unwrap();
        let store = TomlSettingsStore::new(Some(directory.path().join("config.toml")));
        let path = directory.path().join("session.toml");
        fs::write(
            &path,
            "effort = 'xhigh'\n[model_efforts]\n' fable ' = 'high'\n'claude-opus-5-5' = 'max'\n",
        )
        .unwrap();
        let settings = store.load().unwrap();
        let session = settings.session();
        let effort_for = |model: Option<&str>| {
            session.effort_for_model(model.map(|model| model.parse().unwrap()).as_ref())
        };
        assert_eq!(effort_for(Some("fable")), SessionEffort::High);
        assert_eq!(effort_for(Some("claude-opus-5-5")), SessionEffort::Max);
        assert_eq!(effort_for(Some("opus")), SessionEffort::XHigh);
        assert_eq!(effort_for(None), SessionEffort::XHigh);

        for (source, expected) in [
            (
                "[model_efforts]\ndefault = 'high'",
                "`model_efforts` key \"default\"",
            ),
            ("[model_efforts]\nfable = 'huge'", "`model_efforts.fable`"),
            (
                "[model_efforts]\nfable = 'high'\n' fable' = 'low'",
                "names model `fable` more than once",
            ),
            ("[model_efforts]\nfable = 3", "session.toml"),
        ] {
            fs::write(&path, source).unwrap();
            let error = store.load().unwrap_err().to_string();
            assert!(error.contains(expected), "{source}: {error}");
            assert!(error.contains("session.toml"), "{source}: {error}");
        }
    }

    #[test]
    fn session_accounts_resolve_the_configured_agent_account_and_reject_invalid_entries() {
        use pwf_models::session::Agent;
        let directory = tempfile::tempdir().unwrap();
        let store = TomlSettingsStore::new(Some(directory.path().join("config.toml")));
        let path = directory.path().join("session.toml");
        fs::write(
            &path,
            "agent = 'claude:alt'\n[accounts.claude]\nalt = ' claude-alt '\nwork = '/opt/bin/claude-work'\n",
        )
        .unwrap();
        let settings = store.load().unwrap();
        let session = settings.session();
        assert_eq!(session.agent(), Agent::Claude);
        let account = session.account().unwrap();
        assert_eq!(
            (account.name.as_ref(), account.executable.as_ref()),
            ("alt", "claude-alt")
        );
        assert_eq!(
            session
                .accounts()
                .names(Agent::Claude)
                .map(AsRef::as_ref)
                .collect::<Vec<_>>(),
            ["alt", "work"]
        );
        assert!(
            session
                .accounts()
                .get(Agent::Codex, &"alt".parse().unwrap())
                .is_none()
        );
        for source in [
            "agent = 'claude:alt'",
            "agent = 'codex:alt'\n[accounts.claude]\nalt = 'claude-alt'",
            "agent = 'claude:'",
            "[accounts.gemini]\nalt = 'gemini-alt'",
            "[accounts.claude]\n'a b' = 'claude-alt'",
            "[accounts.claude]\nalt = ''",
            "[accounts.claude]\nalt = 'bin/claude-alt'",
            "[accounts.claude]\nalt = 3",
        ] {
            fs::write(&path, source).unwrap();
            let error = store.load().unwrap_err().to_string();
            assert!(error.contains("session.toml"), "{source}: {error}");
        }
    }

    #[test]
    fn session_snippets_reload_custom_ids_and_validate_names_and_text() {
        let directory = tempfile::tempdir().unwrap();
        let store = TomlSettingsStore::new(Some(directory.path().join("config.toml")));
        let path = directory.path().join("session.toml");
        let id = "review_2".parse().unwrap();
        for text in ["review this.", "updated review.\nKeep indentation."] {
            fs::write(&path, format!("[snippets]\nreview_2 = {text:?}\n")).unwrap();
            assert_eq!(
                store.load().unwrap().session().snippets()[&id].as_ref(),
                text
            );
        }
        for source in [
            "[snippets]\n'' = 'empty id'".to_string(),
            "[snippets]\n'g,w' = 'invalid id'".to_string(),
            "[snippets]\n'g w' = 'invalid id'".to_string(),
            "[snippets]\ng = ''".to_string(),
            "[snippets]\ng = '  '".to_string(),
            "[snippets]\ng = 3".to_string(),
            format!("[snippets]\ng = '{}'", "x".repeat(2001)),
            format!("[snippets]\n{} = 'too long id'", "x".repeat(65)),
        ] {
            fs::write(&path, &source).unwrap();
            let error = store.load().unwrap_err().to_string();
            assert!(error.contains("session.toml"), "{source}: {error}");
        }
    }

    #[test]
    fn worktree_settings_select_per_project_setup_commands() {
        let directory = tempfile::tempdir().unwrap();
        let store = TomlSettingsStore::new(Some(directory.path().join("config.toml")));
        let path = directory.path().join("session.toml");
        fs::write(&path, "[worktree.setup]\npwf = ' just setup '\n").unwrap();
        let settings = store.load().unwrap();
        let worktree = settings.session().worktree();
        assert_eq!(
            worktree
                .setup_for(&"PWF".parse().unwrap())
                .map(AsRef::as_ref),
            Some("just setup")
        );
        for source in [
            "[worktree.setup]\n'not a project' = 'just setup'",
            "[worktree.setup]\npwf = ''",
            "[worktree]\nenabled = true",
            "[snippets]\nw = 'work in a separate worktree.'",
        ] {
            fs::write(&path, source).unwrap();
            let error = store.load().unwrap_err().to_string();
            assert!(error.contains("session.toml"), "{source}: {error}");
        }
    }

    #[test]
    fn invalid_session_settings_report_the_path_and_reject_every_settings_read() {
        let directory = tempfile::tempdir().unwrap();
        let store = TomlSettingsStore::new(Some(directory.path().join("config.toml")));
        let path = directory.path().join("session.toml");
        for source in [
            "unknown = true",
            "agent = 'unknown'",
            "agent = 3",
            "model = ''",
            "model = 'default'",
            "model = 'DEFAULT'",
            "model = 3",
            "model = \"a\\nb\"",
            "effort = 'extreme'",
            "effort = 3",
            "invalid toml",
        ] {
            fs::write(&path, source).unwrap();
            for error in [
                store.load().unwrap_err(),
                store.load_task_body_presets().unwrap_err(),
            ] {
                assert!(
                    matches!(error, UserSettingsLoadError::InvalidConfiguration(_)),
                    "{source}: {error}"
                );
                assert!(
                    error.to_string().contains(path.to_str().unwrap()),
                    "{error}"
                );
            }
        }
    }

    #[test]
    fn query_and_body_limits_reload_and_reject_invalid_config_values() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config.toml");
        let store = TomlSettingsStore::new(Some(path.clone()));
        assert_eq!(store.load().unwrap().default_query_limit().into_inner(), 5);
        assert_eq!(store.load().unwrap().task_body_lines_max().into_inner(), 0);
        for (query, body) in [(3, 15), (100_000, 0)] {
            fs::write(
                &path,
                format!("default_query_limit = {query}\ntask_body_lines_max = {body}\n"),
            )
            .unwrap();
            let settings = store.load().unwrap();
            assert_eq!(settings.default_query_limit().into_inner(), query);
            assert_eq!(settings.task_body_lines_max().into_inner(), body);
        }
        for (key, value) in [
            ("default_query_limit", "0"),
            ("default_query_limit", "100001"),
            ("default_query_limit", "-1"),
            ("default_query_limit", "'five'"),
            ("task_body_lines_max", "-1"),
            ("task_body_lines_max", "1.5"),
            ("task_body_lines_max", "'fifteen'"),
        ] {
            fs::write(&path, format!("{key} = {value}\n")).unwrap();
            let error = store.load().unwrap_err().to_string();
            assert!(error.contains(path.to_str().unwrap()), "{error}");
            assert!(error.contains(key), "{error}");
        }
    }

    #[test]
    fn search_backends_reload_and_reject_mixed_or_incomplete_configuration() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config.toml");
        let key_path = directory.path().join("openai-key").display().to_string();
        let store = TomlSettingsStore::new(Some(path.clone()));
        assert!(store.load().unwrap().search_backend().is_none());
        for provider in ["", "provider = 'claude'\n"] {
            fs::write(&path, format!("[search]\n{provider}model = 'test-model'\n")).unwrap();
            assert_eq!(
                store.load().unwrap().search_backend(),
                Some(&TaskSearchBackend::Claude {
                    model: "test-model".parse().unwrap()
                })
            );
        }
        fs::write(
            &path,
            format!("[search]\nprovider = 'openai-decisions'\napi_key_file = '{key_path}'\n"),
        )
        .unwrap();
        assert_eq!(
            store.load().unwrap().search_backend(),
            Some(&TaskSearchBackend::OpenAiDecisions {
                api_key_file: key_path.parse().unwrap()
            })
        );
        for search in [
            "provider = 'unknown'",
            "provider = 'claude'",
            "provider = 'openai-decisions'",
            "api_key_file = '/a/key'",
            "provider = 'claude'\nmodel = 'test-model'\napi_key_file = '/a/key'",
            "provider = 'openai-decisions'\nmodel = 'test-model'\napi_key_file = '/a/key'",
            "provider = 'openai-decisions'\napi_key_file = 'relative-key'",
            "provider = 'openai-decisions'\napi_key_file = '~/key'",
            "provider = 'openai-decisions'\napi_key_file = ''",
            "provider = 'openai-decisions'\napi_key_file = \"/a/ke\\ny\"",
            "model = 'default'",
        ] {
            fs::write(&path, format!("[search]\n{search}\n")).unwrap();
            let error = store.load().unwrap_err().to_string();
            assert!(error.contains(path.to_str().unwrap()), "{error}");
        }
    }

    #[test]
    fn grouping_model_defaults_to_haiku_and_rejects_invalid_names() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config.toml");
        let store = TomlSettingsStore::new(Some(path.clone()));
        assert_eq!(
            store.load().unwrap().grouping_model().as_ref(),
            UserSettings::GROUPING_MODEL_DEFAULT
        );
        fs::write(&path, "grouping_model = 'claude-sonnet-5'\n").unwrap();
        assert_eq!(
            store.load().unwrap().grouping_model().as_ref(),
            "claude-sonnet-5"
        );
        for value in ["''", "'default'", "3"] {
            fs::write(&path, format!("grouping_model = {value}\n")).unwrap();
            let error = store.load().unwrap_err().to_string();
            assert!(error.contains(path.to_str().unwrap()), "{error}");
            assert!(error.contains("grouping_model"), "{value}: {error}");
        }
    }

    #[test]
    fn task_headers_reload_inclusive_fields_and_reject_invalid_selections() {
        use pwf_models::settings::TaskHeaderField;
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config.toml");
        let store = TomlSettingsStore::new(Some(path.clone()));
        fs::write(&path, "task_header_fields = [\"effort\", \"title\"]\n").unwrap();
        assert_eq!(
            store.load().unwrap().task_header_fields().as_slice(),
            &[TaskHeaderField::Effort, TaskHeaderField::Title]
        );
        fs::write(&path, "task_header_fields = []\n").unwrap();
        assert_eq!(store.load().unwrap().task_header_fields().as_slice(), []);
        for value in ["[\"title\", \"title\"]", "[\"unknown\"]", "[1]", "true"] {
            fs::write(&path, format!("task_header_fields = {value}\n")).unwrap();
            let error = store.load().unwrap_err().to_string();
            assert!(error.contains(path.to_str().unwrap()), "{error}");
            assert!(error.contains("task_header_fields"), "{error}");
        }
    }

    #[test]
    fn task_title_separator_loads_without_the_main_config_and_reloads_exact_spacing() {
        let directory = tempfile::tempdir().unwrap();
        let store = TomlSettingsStore::new(Some(directory.path().join("config.toml")));
        let path = directory.path().join("titles.toml");
        assert_eq!(
            store.load().unwrap().task_title_separator().as_ref(),
            " :: "
        );
        for separator in [" ", "", " → ", "  ::  "] {
            fs::write(&path, format!("[task]\nseparator = {separator:?}\n")).unwrap();
            assert_eq!(
                store.load().unwrap().task_title_separator().as_ref(),
                separator
            );
        }
    }

    #[test]
    fn invalid_title_config_reports_its_path_and_rejects_every_settings_read() {
        let directory = tempfile::tempdir().unwrap();
        let store = TomlSettingsStore::new(Some(directory.path().join("config.toml")));
        let path = directory.path().join("titles.toml");
        for source in [
            "[task]\nseparator = 1\n".to_string(),
            "[task]\nunknown = true\n".to_string(),
            "[task]\nseparator = \"\\n\"\n".to_string(),
            format!("[task]\nseparator = {:?}\n", "x".repeat(33)),
        ] {
            fs::write(&path, source).unwrap();
            let error = store.load().unwrap_err();
            assert!(
                error.to_string().contains(&*path.to_string_lossy()),
                "{error}"
            );
            assert!(store.load_task_body_presets().is_err());
        }
    }

    #[test]
    fn task_body_presets_resolve_user_presets_and_project_overrides() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config.toml");
        let store = TomlSettingsStore::new(Some(path.clone()));
        assert_eq!(
            store.load_task_body_presets().unwrap().selected().name(),
            "default"
        );
        fs::write(
            &path,
            concat!(
                "[task_body]\npreset = \"alt\"\n",
                "[task_body.projects]\npwf = \"prompt\"\n",
                "[task_body.presets.prompt]\nsections = [\n",
                "  { marker = \"/g\", title = \"Goals\", level = 3, items = \"numbered\" },\n",
                "  { marker = \"/c\", title = \"Context\", items = \"paragraph\" },\n",
                "  { marker = \"/n\", title = \"Constraints\" },\n",
                "]\n",
            ),
        )
        .unwrap();
        let presets = store.load_task_body_presets().unwrap();
        assert_eq!(presets.selected().name(), "alt");
        let prompt = presets.for_project(&ProjectId::try_new("PWF").unwrap());
        assert_eq!(prompt.name(), "prompt");
        assert_eq!(
            prompt
                .sections()
                .iter()
                .map(|section| (
                    section.marker(),
                    section.header(),
                    section.heading_level().get(),
                    section.item_style()
                ))
                .collect::<Vec<_>>(),
            [
                ("/g", "Goals", 3, MarkerSectionItemStyle::Numbered),
                ("/c", "Context", 2, MarkerSectionItemStyle::Paragraph),
                ("/n", "Constraints", 2, MarkerSectionItemStyle::Bullet),
            ]
        );
        assert_eq!(store.load().unwrap(), UserSettings::default());
    }

    #[test]
    fn invalid_task_body_documents_reject_every_settings_read() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config.toml");
        let store = TomlSettingsStore::new(Some(path.clone()));
        let section =
            "[task_body.presets.mine]\nsections = [{ marker = \"/g\", title = \"Goals\" }]\n";
        for source in [
            "[task_body]\npreset = \"missing\"\n".to_string(),
            "[task_body]\nunknown = true\n".to_string(),
            "[task_body.projects]\npwf = \"missing\"\n".to_string(),
            "[task_body.projects]\npwfxx = \"alt\"\n".to_string(),
            "[task_body.presets.alt]\nsections = [{ marker = \"/g\", title = \"Goals\" }]\n"
                .to_string(),
            "[task_body.presets.mine]\nsections = []\n".to_string(),
            "[task_body.presets.mine]\nsections = [{ marker = \"g\", title = \"Goals\" }]\n"
                .to_string(),
            "[task_body.presets.mine]\nsections = [{ marker = \"/g\", title = \"Report\" }]\n"
                .to_string(),
            section.replace("\" }", "\", level = 7 }"),
            section.replace("\" }", "\", items = \"checkbox\" }"),
            section.replace("\" }", "\", unknown = 1 }"),
            format!(
                "{}\n",
                section.replace("}]", "}, { marker = \"/g\", title = \"Context\" }]")
            ),
        ] {
            fs::write(&path, &source).unwrap();
            for error in [
                store.load().unwrap_err(),
                store.load_task_body_presets().unwrap_err(),
            ] {
                assert!(
                    matches!(error, UserSettingsLoadError::InvalidConfiguration(_)),
                    "{source}: {error:?}"
                );
            }
        }
    }

    #[test]
    fn list_page_size_accepts_supported_limits_and_reloads() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config.toml");
        let store = TomlSettingsStore::new(Some(path.clone()));
        assert_eq!(store.load().unwrap().default_list_page_size().get(), 10);
        for size in [1, 20, 300, 100_000] {
            fs::write(&path, format!("default_list_page_size = {size}\n")).unwrap();
            assert_eq!(store.load().unwrap().default_list_page_size().get(), size);
        }
    }

    #[test]
    fn list_settings_accept_every_cli_sort_field_and_direction() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config.toml");
        let store = TomlSettingsStore::new(Some(path.clone()));
        for field in ["id", "created", "project-id", "priority", "effort", "title"] {
            for suffix in ["", ":asc", ":desc"] {
                fs::write(
                    &path,
                    format!(
                        "default_priority = \"high\"\ndefault_sort_order = \"{field}{suffix}\"\n"
                    ),
                )
                .unwrap();
                let settings = store.load().unwrap();
                assert_eq!(
                    settings.default_priority(),
                    pwf_models::task::PriorityTier::High
                );
                assert_eq!(
                    settings.default_sort_order(),
                    format!("{field}{suffix}").parse().unwrap()
                );
            }
        }
    }

    #[test]
    fn partial_document_overrides_only_the_configured_status_color() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config.toml");
        fs::write(&path, "[colors.task]\nactive = \"#ff8700\"\n").unwrap();
        let store = TomlSettingsStore::new(Some(path));

        let colors = store.load().unwrap().task_status_colors();

        assert_eq!(colors.active(), RgbColor::new(255, 135, 0));
        assert_eq!(colors.done(), RgbColor::new(163, 230, 53));
        assert_eq!(colors.cancelled(), RgbColor::new(255, 107, 138));
        assert_eq!(colors.backlog(), RgbColor::new(234, 179, 8));
    }

    #[test]
    fn backlog_color_accepts_an_override_and_rejects_invalid_values() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config.toml");
        let store = TomlSettingsStore::new(Some(path.clone()));
        fs::write(&path, "[colors.task]\nbacklog = \"#102030\"\n").unwrap();
        assert_eq!(
            store.load().unwrap().task_status_colors().backlog(),
            RgbColor::new(16, 32, 48)
        );
        fs::write(&path, "[colors.task]\nbacklog = \"gold\"\n").unwrap();
        let error = store.load().unwrap_err();
        assert!(error.to_string().contains("colors.task.backlog"));
    }

    #[test]
    fn scoped_colors_override_each_object_independently() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config.toml");
        fs::write(
            &path,
            concat!(
                "[colors.task]\nactive = \"#010203\"\nbacklog = \"#101112\"\n",
                "[colors.project]\nactive = \"#040506\"\npaused = \"#070809\"\n",
                "[colors.note]\nactive = \"#0a0b0c\"\nverified = \"#0d0e0f\"\n",
            ),
        )
        .unwrap();
        let settings = TomlSettingsStore::new(Some(path)).load().unwrap();
        assert_eq!(
            settings.task_status_colors().active(),
            RgbColor::new(1, 2, 3)
        );
        assert_eq!(
            settings.project_status_colors().active(),
            RgbColor::new(4, 5, 6)
        );
        assert_eq!(
            settings.project_status_colors().paused(),
            RgbColor::new(7, 8, 9)
        );
        assert_eq!(
            settings.note_status_colors().active(),
            RgbColor::new(10, 11, 12)
        );
        assert_eq!(
            settings.note_status_colors().verified(),
            RgbColor::new(13, 14, 15)
        );
    }

    #[test]
    fn missing_document_returns_defaults_without_creating_a_file() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("missing").join("config.toml");
        let store = TomlSettingsStore::new(Some(path.clone()));

        assert_eq!(store.load().unwrap(), UserSettings::default());
        assert!(!path.exists());

        fs::create_dir_all(path.parent().unwrap()).unwrap();
        for document in [
            "",
            "[colors]\n",
            "[colors.task]\n[colors.project]\n[colors.note]\n",
        ] {
            fs::write(&path, document).unwrap();
            assert_eq!(store.load().unwrap(), UserSettings::default());
        }
    }

    #[test]
    fn invalid_documents_report_their_path_and_cause() -> anyhow::Result<()> {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config.toml");
        let store = TomlSettingsStore::new(Some(path.clone()));

        for source in [
            "unknown = true\n",
            "default_list_page_size = 0\n",
            "default_list_page_size = -1\n",
            "default_list_page_size = 100001\n",
            "default_list_page_size = 1.5\n",
            "default_list_page_size = \"20\"\n",
            "default_list_page_size = false\n",
            "default_priority = \"urgent\"\n",
            "default_priority = 3\n",
            "datetime_format = \"%J\"\n",
            "datetime_format = \"\"\n",
            "datetime_format = 3\n",
            "default_sort_order = \"title:sideways\"\n",
            "default_sort_order = \"title:asc:desc\"\n",
            "default_sort_order = false\n",
            "[colors.task]\nunknown = \"#ffffff\"\n",
            "[colors.task]\nactive = \"#fff\"\n",
            "[colors.task]\nactive = 42\n",
            "[colors]\nactive = \"#ffffff\"\n",
            "[colors.project]\npaused = \"#gg0000\"\n",
            "[colors.project]\ndone = \"#ffffff\"\n",
            "[colors.note]\nverified = 42\n",
            "[colors.note]\narchived = \"#ffffff\"\n",
        ] {
            fs::write(&path, source).unwrap();
            let error = store.load().unwrap_err();
            let UserSettingsLoadError::InvalidConfiguration(error) = error else {
                anyhow::bail!("expected invalid configuration, got {error:?}");
            };

            assert_eq!(error.path(), path);
            assert!(error.to_string().contains("config.toml"));
        }

        Ok(())
    }

    #[test]
    fn each_load_reads_the_latest_document() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config.toml");
        let store = TomlSettingsStore::new(Some(path.clone()));
        fs::write(&path, "[colors.task]\nactive = \"#010203\"\n").unwrap();
        assert_eq!(
            store.load().unwrap().task_status_colors().active(),
            RgbColor::new(1, 2, 3)
        );

        fs::write(&path, "[colors.task]\nactive = \"#040506\"\n").unwrap();
        assert_eq!(
            store.load().unwrap().task_status_colors().active(),
            RgbColor::new(4, 5, 6)
        );
    }
}
