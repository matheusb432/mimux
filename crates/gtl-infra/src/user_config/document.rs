use std::string::FromUtf8Error;

use gtl_application::{
    projects::project_settings::ConfigProjectSettings,
    settings::{UserSettingsFieldUpdate, UserSettingsPatch},
};
use gtl_models::{
    paths::{ProjectName, ProjectNameError},
    settings::{
        DiffFilesSort, ProjectsPageSize, ProjectsPreferences, ProjectsSort, PushAllExclusions,
        PushConfirmationPreferences, TuiPreferences, UserSettings, ViewerDateFormat,
        ViewerLanguage, ViewerTourVisibility,
    },
    tags::{
        TagPatternName, TagPatternNameError, TagPatternSet, TagPatternSetError, TagPatternSettings,
        TagTemplate, TagTemplateError,
    },
    tui_keybindings::{
        InvalidTuiKeybindings, ParseTuiChordsError, TuiChord, TuiChords, TuiKeybindingAction,
        TuiKeybindingScope, TuiKeybindings,
    },
    viewer::{
        DiffDensity, DiffLayout, InvalidViewerKeybindings, ParseRenderOptionError,
        ParseViewerKeybindingError, RenderOptions, Theme, ViewerKeybinding, ViewerKeybindingAction,
        ViewerKeybindingPlatform, ViewerKeybindings,
    },
};
use serde::Deserialize;
use thiserror::Error;
use toml_edit::{DocumentMut, Item, Value};

const TUI_KEYBINDINGS_TABLE: &str = "tui_keybindings";
const TUI_TABLE: &str = "tui";

#[derive(Debug, Clone, Copy, PartialEq, Eq, strum::Display)]
pub(super) enum UserSettingsDocumentKey {
    #[strum(to_string = "ui_scale_percent")]
    UiScalePercent,
    #[strum(to_string = "reduce_motion")]
    ReduceMotion,
    #[strum(to_string = "language")]
    Language,
    #[strum(to_string = "tour_visibility")]
    TourVisibility,
    #[strum(to_string = "date_format")]
    DateFormat,
    #[strum(to_string = "focus_window_on_diff")]
    FocusWindowOnDiff,
    #[strum(to_string = "wrap_lines")]
    WrapLines,
    #[strum(to_string = "copy_with_line_context")]
    CopyWithLineContext,
    #[strum(to_string = "diff_files_sort")]
    DiffFilesSort,
    #[strum(to_string = "projects_sort")]
    ProjectsSort,
    #[strum(to_string = "projects_page_size")]
    ProjectsPageSize,
    #[strum(to_string = "files_sidebar_visible")]
    FilesSidebarVisible,
    #[strum(to_string = "commits_sidebar_visible")]
    CommitsSidebarVisible,
    #[strum(to_string = "theme")]
    Theme,
    #[strum(to_string = "layout")]
    Layout,
    #[strum(to_string = "density")]
    Density,
    #[strum(to_string = "viewer_push_no_confirmation_projects")]
    ViewerPushNoConfirmationProjects,
    #[strum(to_string = "push.confirm")]
    PushConfirmation,
    #[strum(to_string = "viewer_push.confirm")]
    ViewerPushConfirmation,
    #[strum(to_string = "tui_push.confirm")]
    TuiPushConfirmation,
    #[strum(to_string = "tui.wrap_lines")]
    TuiWrapLines,
    #[strum(to_string = "tui.full_context")]
    TuiFullContext,
    #[strum(to_string = "tui.files_sort")]
    TuiFilesSort,
    #[strum(to_string = "keybindings.search_files")]
    KeybindingsSearchFiles,
    #[strum(to_string = "keybindings.search_text_in_all_files")]
    KeybindingsSearchTextInAllFiles,
    #[strum(to_string = "keybindings.toggle_files_sidebar")]
    KeybindingsToggleFilesSidebar,
    #[strum(to_string = "keybindings.toggle_commits_sidebar")]
    KeybindingsToggleCommitsSidebar,
    #[strum(to_string = "keybindings.push_diff")]
    KeybindingsPushDiff,
    #[strum(to_string = "keybindings.next_tab")]
    KeybindingsNextTab,
    #[strum(to_string = "keybindings.previous_tab")]
    KeybindingsPreviousTab,
    #[strum(to_string = "keybindings.close_tab")]
    KeybindingsCloseTab,
    #[strum(to_string = "keybindings.pin_tab")]
    KeybindingsPinTab,
    #[strum(to_string = "keybindings.close_other_tabs")]
    KeybindingsCloseOtherTabs,
    #[strum(to_string = "keybindings.toggle_file_reviewed")]
    KeybindingsToggleFileReviewed,
    #[strum(to_string = "keybindings.next_comment")]
    KeybindingsNextComment,
    #[strum(to_string = "keybindings.previous_comment")]
    KeybindingsPreviousComment,
    #[strum(to_string = "tui_keybindings.{action}")]
    TuiKeybinding { action: TuiKeybindingAction },

    #[strum(to_string = "tags")]
    DefaultTagPatterns,
    #[strum(to_string = "tags.default")]
    DefaultTagPatternName,
    #[strum(to_string = "tags.patterns")]
    DefaultTagPatternTable,
    #[strum(to_string = "projects")]
    Projects,
    #[strum(to_string = "projects[{index}].name")]
    ProjectName { index: usize },
    #[strum(to_string = "projects[{index}].excluded_from_push_all")]
    ProjectExcludedFromPushAll { index: usize },
    #[strum(to_string = "projects[{index}].tags")]
    ProjectTagPatterns { index: usize },
    #[strum(to_string = "projects[{index}].tags.default")]
    ProjectTagPatternName { index: usize },
    #[strum(to_string = "projects[{index}].tags.patterns")]
    ProjectTagPatternTable { index: usize },
}

impl UserSettingsDocumentKey {
    const fn root(self) -> &'static str {
        match self {
            Self::UiScalePercent => "ui_scale_percent",
            Self::ReduceMotion => "reduce_motion",
            Self::Language => "language",
            Self::DateFormat => "date_format",
            Self::TourVisibility => "tour_visibility",
            Self::FocusWindowOnDiff => "focus_window_on_diff",
            Self::WrapLines => "wrap_lines",
            Self::CopyWithLineContext => "copy_with_line_context",
            Self::DiffFilesSort => "diff_files_sort",
            Self::Theme => "theme",
            Self::ProjectsSort => "projects_sort",
            Self::ProjectsPageSize => "projects_page_size",
            Self::FilesSidebarVisible => "files_sidebar_visible",
            Self::CommitsSidebarVisible => "commits_sidebar_visible",
            Self::Layout => "layout",
            Self::Density => "density",
            Self::ViewerPushNoConfirmationProjects => "viewer_push_no_confirmation_projects",
            Self::PushConfirmation => "push",
            Self::ViewerPushConfirmation => "viewer_push",
            Self::TuiPushConfirmation => "tui_push",
            Self::TuiWrapLines | Self::TuiFullContext | Self::TuiFilesSort => TUI_TABLE,
            Self::KeybindingsSearchFiles
            | Self::KeybindingsSearchTextInAllFiles
            | Self::KeybindingsToggleFilesSidebar
            | Self::KeybindingsToggleCommitsSidebar
            | Self::KeybindingsPushDiff
            | Self::KeybindingsNextTab
            | Self::KeybindingsPreviousTab
            | Self::KeybindingsCloseTab
            | Self::KeybindingsPinTab
            | Self::KeybindingsCloseOtherTabs
            | Self::KeybindingsToggleFileReviewed
            | Self::KeybindingsNextComment
            | Self::KeybindingsPreviousComment => "keybindings",
            Self::TuiKeybinding { .. } => TUI_KEYBINDINGS_TABLE,
            Self::DefaultTagPatterns
            | Self::DefaultTagPatternName
            | Self::DefaultTagPatternTable => "tags",
            Self::Projects
            | Self::ProjectName { .. }
            | Self::ProjectExcludedFromPushAll { .. }
            | Self::ProjectTagPatterns { .. }
            | Self::ProjectTagPatternName { .. }
            | Self::ProjectTagPatternTable { .. } => "projects",
        }
    }

    fn leaf(self) -> &'static str {
        match self {
            Self::UiScalePercent => "ui_scale_percent",
            Self::ReduceMotion => "reduce_motion",
            Self::Language => "language",
            Self::DateFormat => "date_format",
            Self::TourVisibility => "tour_visibility",
            Self::FocusWindowOnDiff => "focus_window_on_diff",
            Self::WrapLines | Self::TuiWrapLines => "wrap_lines",
            Self::CopyWithLineContext => "copy_with_line_context",
            Self::DiffFilesSort => "diff_files_sort",
            Self::Theme => "theme",
            Self::ProjectsSort => "projects_sort",
            Self::ProjectsPageSize => "projects_page_size",
            Self::FilesSidebarVisible => "files_sidebar_visible",
            Self::CommitsSidebarVisible => "commits_sidebar_visible",
            Self::Layout => "layout",
            Self::Density => "density",
            Self::ViewerPushNoConfirmationProjects => "viewer_push_no_confirmation_projects",
            Self::PushConfirmation | Self::ViewerPushConfirmation | Self::TuiPushConfirmation => {
                "confirm"
            }
            Self::TuiFullContext => "full_context",
            Self::TuiFilesSort => "files_sort",
            Self::KeybindingsSearchFiles => "search_files",
            Self::KeybindingsSearchTextInAllFiles => "search_text_in_all_files",
            Self::KeybindingsToggleFilesSidebar => "toggle_files_sidebar",
            Self::KeybindingsToggleCommitsSidebar => "toggle_commits_sidebar",
            Self::KeybindingsPushDiff => "push_diff",
            Self::KeybindingsNextTab => "next_tab",
            Self::KeybindingsPreviousTab => "previous_tab",
            Self::KeybindingsCloseTab => "close_tab",
            Self::KeybindingsPinTab => "pin_tab",
            Self::KeybindingsCloseOtherTabs => "close_other_tabs",
            Self::KeybindingsToggleFileReviewed => "toggle_file_reviewed",
            Self::KeybindingsNextComment => "next_comment",
            Self::KeybindingsPreviousComment => "previous_comment",
            Self::TuiKeybinding { action } => action.into(),

            Self::Projects => "projects",
            Self::ProjectName { .. } => "name",
            Self::ProjectExcludedFromPushAll { .. } => "excluded_from_push_all",
            Self::DefaultTagPatterns | Self::ProjectTagPatterns { .. } => "tags",
            Self::DefaultTagPatternName | Self::ProjectTagPatternName { .. } => "default",
            Self::DefaultTagPatternTable | Self::ProjectTagPatternTable { .. } => "patterns",
        }
    }

    const fn container(self) -> &'static str {
        match self {
            Self::UiScalePercent => "ui_scale_percent",
            Self::ReduceMotion => "reduce_motion",
            Self::Language => "language",
            Self::DateFormat => "date_format",
            Self::TourVisibility => "tour_visibility",
            Self::FocusWindowOnDiff => "focus_window_on_diff",
            Self::WrapLines => "wrap_lines",
            Self::CopyWithLineContext => "copy_with_line_context",
            Self::DiffFilesSort => "diff_files_sort",
            Self::Theme => "theme",
            Self::ProjectsSort => "projects_sort",
            Self::ProjectsPageSize => "projects_page_size",
            Self::FilesSidebarVisible => "files_sidebar_visible",
            Self::CommitsSidebarVisible => "commits_sidebar_visible",
            Self::Layout => "layout",
            Self::Density => "density",
            Self::ViewerPushNoConfirmationProjects => "viewer_push_no_confirmation_projects",
            Self::PushConfirmation => "push",
            Self::ViewerPushConfirmation => "viewer_push",
            Self::TuiPushConfirmation => "tui_push",
            Self::TuiWrapLines | Self::TuiFullContext | Self::TuiFilesSort => TUI_TABLE,
            Self::KeybindingsSearchFiles
            | Self::KeybindingsSearchTextInAllFiles
            | Self::KeybindingsToggleFilesSidebar
            | Self::KeybindingsToggleCommitsSidebar
            | Self::KeybindingsPushDiff
            | Self::KeybindingsNextTab
            | Self::KeybindingsPreviousTab
            | Self::KeybindingsCloseTab
            | Self::KeybindingsPinTab
            | Self::KeybindingsCloseOtherTabs
            | Self::KeybindingsToggleFileReviewed
            | Self::KeybindingsNextComment
            | Self::KeybindingsPreviousComment => "keybindings",
            Self::TuiKeybinding { .. } => TUI_KEYBINDINGS_TABLE,
            Self::DefaultTagPatterns
            | Self::DefaultTagPatternName
            | Self::DefaultTagPatternTable
            | Self::ProjectTagPatterns { .. }
            | Self::ProjectTagPatternName { .. }
            | Self::ProjectTagPatternTable { .. } => "tags",
            Self::Projects | Self::ProjectName { .. } | Self::ProjectExcludedFromPushAll { .. } => {
                "projects"
            }
        }
    }

    fn nested(self) -> (&'static str, &'static str) {
        (self.container(), self.leaf())
    }
}

#[derive(Debug, Error)]
pub(super) enum UserSettingsDocumentError {
    #[error("user settings are not UTF-8: {0}")]
    Encoding(#[from] FromUtf8Error),
    #[error("user settings TOML syntax is invalid: {0}")]
    TomlSyntax(#[source] toml_edit::TomlError),
    #[error("user settings TOML schema is invalid: {0}")]
    TomlSchema(#[source] toml::de::Error),
    #[error("`{key}` must be a string")]
    ExpectedString { key: UserSettingsDocumentKey },
    #[error("`{key}` must be a boolean")]
    ExpectedBoolean { key: UserSettingsDocumentKey },
    #[error("`{key}` is required")]
    MissingField { key: UserSettingsDocumentKey },
    #[error("`{key}` is invalid: {source}")]
    InvalidRenderOption {
        key: UserSettingsDocumentKey,
        #[source]
        source: ParseRenderOptionError,
    },
    #[error("`{key}` is invalid: {source}")]
    InvalidKeybinding {
        key: UserSettingsDocumentKey,
        #[source]
        source: ParseViewerKeybindingError,
    },
    #[error("`{key}` is invalid on this platform: {source}")]
    InvalidKeybindingSet {
        key: UserSettingsDocumentKey,
        #[source]
        source: InvalidViewerKeybindings,
    },
    #[error("`{first}` conflicts with `{second}`: {source}")]
    ConflictingKeybindings {
        first: UserSettingsDocumentKey,
        second: UserSettingsDocumentKey,
        #[source]
        source: InvalidViewerKeybindings,
    },
    #[error("`{TUI_KEYBINDINGS_TABLE}.{name}` is not a terminal UI action")]
    UnknownTuiKeybindingAction { name: String },
    #[error("`{key}` must be a key chord or a list of key chords")]
    ExpectedTuiChords { key: UserSettingsDocumentKey },
    #[error("`{key}` is invalid: {reason}")]
    InvalidTuiChords {
        key: UserSettingsDocumentKey,
        reason: ParseTuiChordsError,
    },
    #[error("`{first}` and `{second}` both bind `{chord}` in the {scope}")]
    ConflictingTuiKeybindings {
        first: UserSettingsDocumentKey,
        second: UserSettingsDocumentKey,
        chord: TuiChord,
        scope: TuiKeybindingScope,
    },
    #[error("`{key}` is invalid: {source}")]
    InvalidProjectName {
        key: UserSettingsDocumentKey,
        #[source]
        source: ProjectNameError,
    },
    #[error("`{key}` contains duplicate project name `{name}`")]
    DuplicateProjectName {
        key: UserSettingsDocumentKey,
        name: ProjectName,
    },
    #[error("`{key}` must be a table of tag templates")]
    ExpectedTagPatternTable { key: UserSettingsDocumentKey },
    #[error("`{key}` entry `{name}` must be a string")]
    ExpectedTagTemplateString {
        key: UserSettingsDocumentKey,
        name: String,
    },
    #[error("`{key}` is invalid: {source}")]
    InvalidTagPatternName {
        key: UserSettingsDocumentKey,
        #[source]
        source: TagPatternNameError,
    },
    #[error("`{key}` entry `{name}` is invalid: {source}")]
    InvalidTagTemplate {
        key: UserSettingsDocumentKey,
        name: String,
        #[source]
        source: TagTemplateError,
    },
    #[error("`{key}` is invalid: {source}")]
    InvalidTagPatternSet {
        key: UserSettingsDocumentKey,
        #[source]
        source: TagPatternSetError,
    },
}

/// A TOML document whose complete supported schema and domain values are valid.
pub(super) struct UserSettingsDocument {
    raw: String,
    editable: DocumentMut,
    settings: UserSettings,
    projects_preferences: ProjectsPreferences,
}

impl UserSettingsDocument {
    pub(super) fn parse(bytes: Vec<u8>) -> Result<Self, UserSettingsDocumentError> {
        let raw = String::from_utf8(bytes)?;
        let mut editable = raw
            .parse::<DocumentMut>()
            .map_err(UserSettingsDocumentError::TomlSyntax)?;
        // Retired preferences must not invalidate otherwise supported settings.
        editable.remove("projects_view");
        let (settings, projects_preferences) = parse_settings(&editable.to_string())?;
        Ok(Self {
            raw,
            editable,
            settings,
            projects_preferences,
        })
    }

    pub(super) fn into_viewer_settings(self) -> (UserSettings, ProjectsPreferences) {
        (self.settings, self.projects_preferences)
    }

    pub(super) fn apply(mut self, patch: UserSettingsPatch) -> UserSettingsDocumentEdit {
        apply_settings_patch(&mut self.editable, patch);
        let edited = self.editable.to_string();
        if edited == self.raw {
            UserSettingsDocumentEdit::Unchanged
        } else {
            UserSettingsDocumentEdit::Changed(edited)
        }
    }
}

pub(super) enum UserSettingsDocumentEdit {
    Changed(String),
    Unchanged,
}

type RawSettingValue = toml::Value;

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawUserSettingsDocument {
    #[serde(default)]
    ui_scale_percent: gtl_models::settings::ViewerScalePercent,
    reduce_motion: Option<RawSettingValue>,
    #[serde(default)]
    language: ViewerLanguage,
    #[serde(default)]
    date_format: ViewerDateFormat,
    #[serde(default)]
    tour_visibility: ViewerTourVisibility,
    focus_window_on_diff: Option<RawSettingValue>,
    files_sidebar_visible: Option<RawSettingValue>,
    commits_sidebar_visible: Option<RawSettingValue>,
    #[serde(default)]
    wrap_lines: Option<RawSettingValue>,
    copy_with_line_context: Option<RawSettingValue>,
    #[serde(default)]
    diff_files_sort: DiffFilesSort,
    #[serde(default)]
    projects_sort: ProjectsSort,
    projects_page_size: Option<RawSettingValue>,
    #[serde(default)]
    theme: Option<RawSettingValue>,
    #[serde(default)]
    layout: Option<RawSettingValue>,
    #[serde(default)]
    density: Option<RawSettingValue>,
    #[serde(default)]
    push: Option<RawPushSettingsDocument>,
    #[serde(default)]
    viewer_push: Option<RawPushSettingsDocument>,
    #[serde(default)]
    tui_push: Option<RawPushSettingsDocument>,
    #[serde(default)]
    viewer_push_no_confirmation_projects: std::collections::BTreeSet<ProjectName>,
    #[serde(default)]
    keybindings: Option<RawKeybindingsDocument>,
    #[serde(default)]
    tui_keybindings: toml::Table,
    #[serde(default)]
    tui: RawTuiSettingsDocument,
    #[serde(default)]
    tags: Option<RawTagSettingsDocument>,
    /// `[[projects]]` entries, which the git module moved into its project settings; gtl reads
    /// them only for that import.
    #[serde(default)]
    #[expect(dead_code, reason = "the entries are accepted and ignored")]
    projects: Vec<toml::Table>,
}

/// The `[[projects]]` entries alone, as the git module's one import reads them.
#[derive(Debug, Default, Deserialize)]
struct RawConfigProjectsDocument {
    #[serde(default)]
    projects: Vec<RawProjectSettingsDocument>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawTagSettingsDocument {
    #[serde(default)]
    default: Option<RawSettingValue>,
    #[serde(default)]
    patterns: Option<RawSettingValue>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawTuiSettingsDocument {
    wrap_lines: Option<RawSettingValue>,
    full_context: Option<RawSettingValue>,
    #[serde(default)]
    files_sort: DiffFilesSort,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPushSettingsDocument {
    #[serde(default)]
    confirm: Option<RawSettingValue>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawKeybindingsDocument {
    next_tab: Option<RawSettingValue>,
    previous_tab: Option<RawSettingValue>,
    close_tab: Option<RawSettingValue>,
    pin_tab: Option<RawSettingValue>,
    close_other_tabs: Option<RawSettingValue>,
    toggle_file_reviewed: Option<RawSettingValue>,
    next_comment: Option<RawSettingValue>,
    previous_comment: Option<RawSettingValue>,

    push_diff: Option<RawSettingValue>,
    toggle_files_sidebar: Option<RawSettingValue>,
    toggle_commits_sidebar: Option<RawSettingValue>,
    #[serde(default)]
    search_files: Option<RawSettingValue>,
    #[serde(default)]
    search_text_in_all_files: Option<RawSettingValue>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawProjectSettingsDocument {
    #[serde(default)]
    name: Option<RawSettingValue>,
    #[serde(default)]
    excluded_from_push_all: Option<RawSettingValue>,
    #[serde(default)]
    tags: Option<RawTagSettingsDocument>,
}

#[derive(Debug, Clone, Copy)]
enum TagPatternScope {
    UserDefault,
    Project { index: usize },
}

impl TagPatternScope {
    const fn set_key(self) -> UserSettingsDocumentKey {
        match self {
            Self::UserDefault => UserSettingsDocumentKey::DefaultTagPatterns,
            Self::Project { index } => UserSettingsDocumentKey::ProjectTagPatterns { index },
        }
    }

    const fn default_key(self) -> UserSettingsDocumentKey {
        match self {
            Self::UserDefault => UserSettingsDocumentKey::DefaultTagPatternName,
            Self::Project { index } => UserSettingsDocumentKey::ProjectTagPatternName { index },
        }
    }

    const fn table_key(self) -> UserSettingsDocumentKey {
        match self {
            Self::UserDefault => UserSettingsDocumentKey::DefaultTagPatternTable,
            Self::Project { index } => UserSettingsDocumentKey::ProjectTagPatternTable { index },
        }
    }
}

fn tag_pattern_set(
    scope: TagPatternScope,
    document: RawTagSettingsDocument,
) -> Result<TagPatternSet, UserSettingsDocumentError> {
    let default = optional_string(scope.default_key(), document.default)?
        .map(|name| tag_pattern_name(scope.default_key(), name))
        .transpose()?;
    let table_key = scope.table_key();
    let entries = match document.patterns {
        Some(RawSettingValue::Table(entries)) => entries,
        Some(_) => {
            return Err(UserSettingsDocumentError::ExpectedTagPatternTable { key: table_key });
        }
        None => return Err(UserSettingsDocumentError::MissingField { key: table_key }),
    };
    let mut patterns = Vec::with_capacity(entries.len());
    for (name, value) in entries {
        let template = value
            .as_str()
            .ok_or_else(|| UserSettingsDocumentError::ExpectedTagTemplateString {
                key: table_key,
                name: name.clone(),
            })?
            .parse::<TagTemplate>()
            .map_err(|source| UserSettingsDocumentError::InvalidTagTemplate {
                key: table_key,
                name: name.clone(),
                source,
            })?;
        patterns.push((tag_pattern_name(table_key, name)?, template));
    }
    TagPatternSet::try_new(patterns, default).map_err(|source| {
        UserSettingsDocumentError::InvalidTagPatternSet {
            key: scope.set_key(),
            source,
        }
    })
}

fn tag_pattern_name(
    key: UserSettingsDocumentKey,
    name: String,
) -> Result<TagPatternName, UserSettingsDocumentError> {
    TagPatternName::try_new(name)
        .map_err(|source| UserSettingsDocumentError::InvalidTagPatternName { key, source })
}

fn parse_settings(
    raw: &str,
) -> Result<(UserSettings, ProjectsPreferences), UserSettingsDocumentError> {
    let document = toml::from_str::<RawUserSettingsDocument>(raw)
        .map_err(UserSettingsDocumentError::TomlSchema)?;
    let theme = optional_string(UserSettingsDocumentKey::Theme, document.theme)?
        .map(|value| match value.as_str() {
            "verdant" | "noir" | "light" | "hearth" => Ok(Theme::default()),
            _ => parse_render_option(UserSettingsDocumentKey::Theme, &value),
        })
        .transpose()?;
    let layout = optional_string(UserSettingsDocumentKey::Layout, document.layout)?
        .map(|value| parse_render_option(UserSettingsDocumentKey::Layout, &value))
        .transpose()?
        .unwrap_or(DiffLayout::Unified);
    let density = optional_string(UserSettingsDocumentKey::Density, document.density)?
        .map(|value| parse_render_option(UserSettingsDocumentKey::Density, &value))
        .transpose()?
        .unwrap_or(DiffDensity::Compact);
    let wrap_lines =
        optional_bool(UserSettingsDocumentKey::WrapLines, document.wrap_lines)?.unwrap_or(false);
    let copy_with_line_context = optional_bool(
        UserSettingsDocumentKey::CopyWithLineContext,
        document.copy_with_line_context,
    )?
    .unwrap_or(UserSettings::COPY_WITH_LINE_CONTEXT_DEFAULT);
    let focus_window_on_diff = optional_bool(
        UserSettingsDocumentKey::FocusWindowOnDiff,
        document.focus_window_on_diff,
    )?
    .unwrap_or(true);
    let accessibility = gtl_models::settings::ViewerAccessibility {
        ui_scale_percent: document.ui_scale_percent,
        reduce_motion: optional_bool(
            UserSettingsDocumentKey::ReduceMotion,
            document.reduce_motion,
        )?
        .unwrap_or(false),
    };
    let sidebars = gtl_models::viewer::ViewerSidebarVisibility {
        files: optional_bool(
            UserSettingsDocumentKey::FilesSidebarVisible,
            document.files_sidebar_visible,
        )?
        .unwrap_or(true),
        commits: optional_bool(
            UserSettingsDocumentKey::CommitsSidebarVisible,
            document.commits_sidebar_visible,
        )?
        .unwrap_or(true),
    };
    let keybindings = parse_keybindings(document.keybindings.unwrap_or_default())?;
    let tui_keybindings = parse_tui_keybindings(document.tui_keybindings)?;
    let tui_preferences = tui_preferences(document.tui)?;
    let push_confirmation =
        push_confirmation(document.push, document.viewer_push, document.tui_push)?;
    let tag_patterns_default = document
        .tags
        .map(|tags| tag_pattern_set(TagPatternScope::UserDefault, tags))
        .transpose()?;
    Ok((
        UserSettings::new(
            theme,
            RenderOptions::new(layout, density).with_wrap_lines(wrap_lines),
            keybindings,
            push_confirmation.cli_required,
            PushAllExclusions::default(),
        )
        .with_viewer_push_no_confirmation_projects(document.viewer_push_no_confirmation_projects)
        .with_viewer_push_confirmation_required(push_confirmation.viewer_required)
        .with_tui_push_confirmation_required(push_confirmation.tui_required)
        .with_tui_keybindings(tui_keybindings)
        .with_tui_preferences(tui_preferences)
        .with_accessibility(accessibility)
        .with_language(document.language)
        .with_date_format(document.date_format)
        .with_tour_visibility(document.tour_visibility)
        .with_focus_window_on_diff(focus_window_on_diff)
        .with_copy_with_line_context(copy_with_line_context)
        .with_diff_files_sort(document.diff_files_sort)
        .with_sidebar_visibility(sidebars)
        .with_tag_patterns(TagPatternSettings::new(tag_patterns_default, [])),
        ProjectsPreferences {
            sort: document.projects_sort,
            page_size: document
                .projects_page_size
                .and_then(|value| value.as_integer())
                .and_then(|value| u32::try_from(value).ok())
                .and_then(|value| ProjectsPageSize::try_new(value).ok())
                .unwrap_or_default(),
        },
    ))
}

fn parse_keybindings(
    document: RawKeybindingsDocument,
) -> Result<ViewerKeybindings, UserSettingsDocumentError> {
    let platform = ViewerKeybindingPlatform::current();
    let search_files = optional_keybinding(
        UserSettingsDocumentKey::KeybindingsSearchFiles,
        document.search_files,
    )?;
    let search_text_in_all_files = optional_keybinding(
        UserSettingsDocumentKey::KeybindingsSearchTextInAllFiles,
        document.search_text_in_all_files,
    )?;
    let toggle_files_sidebar = optional_keybinding(
        UserSettingsDocumentKey::KeybindingsToggleFilesSidebar,
        document.toggle_files_sidebar,
    )?;
    let toggle_commits_sidebar = optional_keybinding(
        UserSettingsDocumentKey::KeybindingsToggleCommitsSidebar,
        document.toggle_commits_sidebar,
    )?;
    let push_diff = optional_keybinding(
        UserSettingsDocumentKey::KeybindingsPushDiff,
        document.push_diff,
    )?;
    let next_tab = optional_keybinding(
        UserSettingsDocumentKey::KeybindingsNextTab,
        document.next_tab,
    )?;
    let previous_tab = optional_keybinding(
        UserSettingsDocumentKey::KeybindingsPreviousTab,
        document.previous_tab,
    )?;
    let close_tab = optional_keybinding(
        UserSettingsDocumentKey::KeybindingsCloseTab,
        document.close_tab,
    )?;
    let pin_tab =
        optional_keybinding(UserSettingsDocumentKey::KeybindingsPinTab, document.pin_tab)?;
    let close_other_tabs = optional_keybinding(
        UserSettingsDocumentKey::KeybindingsCloseOtherTabs,
        document.close_other_tabs,
    )?;
    let toggle_file_reviewed = optional_keybinding(
        UserSettingsDocumentKey::KeybindingsToggleFileReviewed,
        document.toggle_file_reviewed,
    )?;
    let next_comment = optional_keybinding(
        UserSettingsDocumentKey::KeybindingsNextComment,
        document.next_comment,
    )?;
    let previous_comment = optional_keybinding(
        UserSettingsDocumentKey::KeybindingsPreviousComment,
        document.previous_comment,
    )?;
    ViewerKeybindings::try_from_overrides(platform, |action| match action {
        ViewerKeybindingAction::SearchFiles => search_files,
        ViewerKeybindingAction::SearchTextInAllFiles => search_text_in_all_files,
        ViewerKeybindingAction::ToggleFilesSidebar => toggle_files_sidebar,
        ViewerKeybindingAction::ToggleCommitsSidebar => toggle_commits_sidebar,
        ViewerKeybindingAction::PushDiff => push_diff,
        ViewerKeybindingAction::NextTab => next_tab,
        ViewerKeybindingAction::PreviousTab => previous_tab,
        ViewerKeybindingAction::CloseTab => close_tab,
        ViewerKeybindingAction::PinTab => pin_tab,
        ViewerKeybindingAction::CloseOtherTabs => close_other_tabs,
        ViewerKeybindingAction::ToggleFileReviewed => toggle_file_reviewed,
        ViewerKeybindingAction::NextComment => next_comment,
        ViewerKeybindingAction::PreviousComment => previous_comment,
    })
    .map_err(|source| match source {
        InvalidViewerKeybindings::AmbiguousModifiers { action } => {
            UserSettingsDocumentError::InvalidKeybindingSet {
                key: keybinding_document_key(action),
                source,
            }
        }
        InvalidViewerKeybindings::Conflict { first, second, .. } => {
            UserSettingsDocumentError::ConflictingKeybindings {
                first: keybinding_document_key(first),
                second: keybinding_document_key(second),
                source,
            }
        }
    })
}

const fn keybinding_document_key(action: ViewerKeybindingAction) -> UserSettingsDocumentKey {
    match action {
        ViewerKeybindingAction::NextTab => UserSettingsDocumentKey::KeybindingsNextTab,
        ViewerKeybindingAction::PreviousTab => UserSettingsDocumentKey::KeybindingsPreviousTab,
        ViewerKeybindingAction::CloseTab => UserSettingsDocumentKey::KeybindingsCloseTab,
        ViewerKeybindingAction::PinTab => UserSettingsDocumentKey::KeybindingsPinTab,
        ViewerKeybindingAction::CloseOtherTabs => {
            UserSettingsDocumentKey::KeybindingsCloseOtherTabs
        }
        ViewerKeybindingAction::ToggleFileReviewed => {
            UserSettingsDocumentKey::KeybindingsToggleFileReviewed
        }
        ViewerKeybindingAction::NextComment => UserSettingsDocumentKey::KeybindingsNextComment,
        ViewerKeybindingAction::PreviousComment => {
            UserSettingsDocumentKey::KeybindingsPreviousComment
        }
        ViewerKeybindingAction::PushDiff => UserSettingsDocumentKey::KeybindingsPushDiff,
        ViewerKeybindingAction::ToggleFilesSidebar => {
            UserSettingsDocumentKey::KeybindingsToggleFilesSidebar
        }
        ViewerKeybindingAction::ToggleCommitsSidebar => {
            UserSettingsDocumentKey::KeybindingsToggleCommitsSidebar
        }
        ViewerKeybindingAction::SearchFiles => UserSettingsDocumentKey::KeybindingsSearchFiles,
        ViewerKeybindingAction::SearchTextInAllFiles => {
            UserSettingsDocumentKey::KeybindingsSearchTextInAllFiles
        }
    }
}

fn parse_tui_keybindings(table: toml::Table) -> Result<TuiKeybindings, UserSettingsDocumentError> {
    let mut overrides = Vec::with_capacity(table.len());
    for (name, value) in table {
        let Ok(action) = name.parse::<TuiKeybindingAction>() else {
            return Err(UserSettingsDocumentError::UnknownTuiKeybindingAction { name });
        };
        let key = UserSettingsDocumentKey::TuiKeybinding { action };
        let chords = match &value {
            RawSettingValue::String(chord) => chord.parse::<TuiChords>(),
            RawSettingValue::Array(chords) => TuiChords::parse_all(
                chords
                    .iter()
                    .map(RawSettingValue::as_str)
                    .collect::<Option<Vec<_>>>()
                    .ok_or(UserSettingsDocumentError::ExpectedTuiChords { key })?,
            ),
            _ => return Err(UserSettingsDocumentError::ExpectedTuiChords { key }),
        }
        .map_err(|reason| UserSettingsDocumentError::InvalidTuiChords { key, reason })?;
        overrides.push((action, chords));
    }
    TuiKeybindings::try_from_overrides(overrides).map_err(|conflict| match conflict {
        InvalidTuiKeybindings::Conflict {
            first,
            second,
            chord,
            scope,
        } => UserSettingsDocumentError::ConflictingTuiKeybindings {
            first: UserSettingsDocumentKey::TuiKeybinding { action: first },
            second: UserSettingsDocumentKey::TuiKeybinding { action: second },
            chord,
            scope,
        },
    })
}

fn optional_keybinding(
    key: UserSettingsDocumentKey,
    value: Option<RawSettingValue>,
) -> Result<Option<ViewerKeybinding>, UserSettingsDocumentError> {
    optional_string(key, value)?
        .map(|value| {
            value
                .parse()
                .map_err(|source| UserSettingsDocumentError::InvalidKeybinding { key, source })
        })
        .transpose()
}

fn parse_render_option<T>(
    key: UserSettingsDocumentKey,
    value: &str,
) -> Result<T, UserSettingsDocumentError>
where
    T: std::str::FromStr<Err = ParseRenderOptionError>,
{
    value
        .parse()
        .map_err(|source| UserSettingsDocumentError::InvalidRenderOption { key, source })
}

fn optional_string(
    key: UserSettingsDocumentKey,
    value: Option<RawSettingValue>,
) -> Result<Option<String>, UserSettingsDocumentError> {
    value
        .map(|value| {
            value
                .as_str()
                .map(str::to_owned)
                .ok_or(UserSettingsDocumentError::ExpectedString { key })
        })
        .transpose()
}

fn push_confirmation(
    cli: Option<RawPushSettingsDocument>,
    viewer: Option<RawPushSettingsDocument>,
    tui: Option<RawPushSettingsDocument>,
) -> Result<PushConfirmationPreferences, UserSettingsDocumentError> {
    let required = |key, section: Option<RawPushSettingsDocument>, default| {
        Ok::<_, UserSettingsDocumentError>(
            optional_bool(key, section.and_then(|push| push.confirm))?.unwrap_or(default),
        )
    };
    Ok(PushConfirmationPreferences {
        cli_required: required(
            UserSettingsDocumentKey::PushConfirmation,
            cli,
            UserSettings::PUSH_CONFIRMATION_REQUIRED_DEFAULT,
        )?,
        viewer_required: required(
            UserSettingsDocumentKey::ViewerPushConfirmation,
            viewer,
            UserSettings::VIEWER_PUSH_CONFIRMATION_REQUIRED_DEFAULT,
        )?,
        tui_required: required(
            UserSettingsDocumentKey::TuiPushConfirmation,
            tui,
            UserSettings::TUI_PUSH_CONFIRMATION_REQUIRED_DEFAULT,
        )?,
    })
}

fn tui_preferences(
    document: RawTuiSettingsDocument,
) -> Result<TuiPreferences, UserSettingsDocumentError> {
    let defaults = TuiPreferences::default();
    let flag = |key, value, default| {
        Ok::<_, UserSettingsDocumentError>(optional_bool(key, value)?.unwrap_or(default))
    };
    Ok(TuiPreferences {
        wrap_lines: flag(
            UserSettingsDocumentKey::TuiWrapLines,
            document.wrap_lines,
            defaults.wrap_lines,
        )?,
        full_context: flag(
            UserSettingsDocumentKey::TuiFullContext,
            document.full_context,
            defaults.full_context,
        )?,
        files_sort: document.files_sort,
    })
}

fn optional_bool(
    key: UserSettingsDocumentKey,
    value: Option<RawSettingValue>,
) -> Result<Option<bool>, UserSettingsDocumentError> {
    value
        .map(|value| {
            value
                .as_bool()
                .ok_or(UserSettingsDocumentError::ExpectedBoolean { key })
        })
        .transpose()
}

/// Reads the `[[projects]]` entries of a config.toml, which named each project by its checkout
/// directory's name.
pub(super) fn parse_config_project_settings(
    raw: &str,
) -> Result<Vec<ConfigProjectSettings>, UserSettingsDocumentError> {
    let document = toml::from_str::<RawConfigProjectsDocument>(raw)
        .map_err(UserSettingsDocumentError::TomlSchema)?;
    project_settings(document.projects)
}

fn project_settings(
    projects: Vec<RawProjectSettingsDocument>,
) -> Result<Vec<ConfigProjectSettings>, UserSettingsDocumentError> {
    let mut entries = Vec::with_capacity(projects.len());
    let mut project_names = std::collections::BTreeSet::new();

    for (index, project) in projects.into_iter().enumerate() {
        let name_key = UserSettingsDocumentKey::ProjectName { index };
        let name = optional_string(name_key, project.name)?
            .ok_or(UserSettingsDocumentError::MissingField { key: name_key })?;
        let name = ProjectName::try_new(name).map_err(|source| {
            UserSettingsDocumentError::InvalidProjectName {
                key: name_key,
                source,
            }
        })?;
        if !project_names.insert(name.clone()) {
            return Err(UserSettingsDocumentError::DuplicateProjectName {
                key: UserSettingsDocumentKey::Projects,
                name,
            });
        }

        let tag_patterns = project
            .tags
            .map(|tags| tag_pattern_set(TagPatternScope::Project { index }, tags))
            .transpose()?;
        let excluded_from_push_all = optional_bool(
            UserSettingsDocumentKey::ProjectExcludedFromPushAll { index },
            project.excluded_from_push_all,
        )?
        .unwrap_or(false);
        entries.push(ConfigProjectSettings {
            name,
            excluded_from_push_all,
            tag_patterns,
        });
    }

    Ok(entries)
}

fn apply_settings_patch(document: &mut DocumentMut, patch: UserSettingsPatch) {
    apply_keybindings(document, &patch.keybindings);
    apply_tui_preferences(document, &patch);
    for (key, update) in [
        (UserSettingsDocumentKey::ReduceMotion, patch.reduce_motion),
        (
            UserSettingsDocumentKey::FocusWindowOnDiff,
            patch.focus_window_on_diff,
        ),
        (
            UserSettingsDocumentKey::FilesSidebarVisible,
            patch.files_sidebar_visible,
        ),
        (
            UserSettingsDocumentKey::CommitsSidebarVisible,
            patch.commits_sidebar_visible,
        ),
        (
            UserSettingsDocumentKey::CopyWithLineContext,
            patch.copy_with_line_context,
        ),
    ] {
        match update {
            UserSettingsFieldUpdate::Update(value) => {
                set_value(&mut document[key.root()], Value::from(value));
            }
            UserSettingsFieldUpdate::Clear => {
                document.remove(key.root());
            }
            UserSettingsFieldUpdate::Unchanged => {}
        }
    }
    match patch.wrap_lines {
        UserSettingsFieldUpdate::Update(value) => set_value(
            &mut document[UserSettingsDocumentKey::WrapLines.root()],
            Value::from(value),
        ),
        UserSettingsFieldUpdate::Clear => {
            document.remove(UserSettingsDocumentKey::WrapLines.root());
        }
        UserSettingsFieldUpdate::Unchanged => {}
    }
    match patch.ui_scale_percent {
        UserSettingsFieldUpdate::Update(value) => set_value(
            &mut document[UserSettingsDocumentKey::UiScalePercent.root()],
            Value::from(i64::from(value.into_inner())),
        ),
        UserSettingsFieldUpdate::Clear => {
            document.remove(UserSettingsDocumentKey::UiScalePercent.root());
        }
        UserSettingsFieldUpdate::Unchanged => {}
    }
    match patch.projects_page_size {
        UserSettingsFieldUpdate::Update(value) => set_value(
            &mut document[UserSettingsDocumentKey::ProjectsPageSize.root()],
            Value::from(i64::from(value.into_inner())),
        ),
        UserSettingsFieldUpdate::Clear => {
            document.remove(UserSettingsDocumentKey::ProjectsPageSize.root());
        }
        UserSettingsFieldUpdate::Unchanged => {}
    }
    apply_root_string(
        document,
        UserSettingsDocumentKey::ProjectsSort,
        patch.projects_sort,
    );
    apply_root_string(
        document,
        UserSettingsDocumentKey::DiffFilesSort,
        patch.diff_files_sort,
    );
    apply_root_string(document, UserSettingsDocumentKey::Language, patch.language);
    apply_root_string(
        document,
        UserSettingsDocumentKey::DateFormat,
        patch.date_format,
    );
    apply_root_string(
        document,
        UserSettingsDocumentKey::TourVisibility,
        patch.tour_visibility,
    );
    apply_root_string(document, UserSettingsDocumentKey::Theme, patch.theme);
    apply_root_string(document, UserSettingsDocumentKey::Layout, patch.layout);
    apply_root_string(document, UserSettingsDocumentKey::Density, patch.density);
    apply_viewer_push_preferences(
        document,
        &patch.viewer_push_confirmation_required,
        patch.viewer_push_no_confirmation_projects,
    );
    apply_nested_bool(
        document,
        UserSettingsDocumentKey::PushConfirmation,
        &patch.push_confirmation_required,
    );
    apply_nested_bool(
        document,
        UserSettingsDocumentKey::TuiPushConfirmation,
        &patch.tui_push_confirmation_required,
    );
}

fn apply_tui_preferences(document: &mut DocumentMut, patch: &UserSettingsPatch) {
    for (key, update) in [
        (UserSettingsDocumentKey::TuiWrapLines, &patch.tui_wrap_lines),
        (
            UserSettingsDocumentKey::TuiFullContext,
            &patch.tui_full_context,
        ),
    ] {
        apply_nested_bool(document, key, update);
    }
    apply_nested_string(
        document,
        UserSettingsDocumentKey::TuiFilesSort,
        patch.tui_files_sort.clone(),
    );
}

fn apply_keybindings(
    document: &mut DocumentMut,
    update: &UserSettingsFieldUpdate<ViewerKeybindings>,
) {
    match update {
        UserSettingsFieldUpdate::Update(bindings) => {
            for action in ViewerKeybindingAction::ALL {
                let key = keybinding_document_key(action);
                let (section, field) = key.nested();
                set_value(
                    &mut document[section][field],
                    Value::from(bindings[action].to_string()),
                );
            }
        }
        UserSettingsFieldUpdate::Clear => {
            document.remove("keybindings");
        }
        UserSettingsFieldUpdate::Unchanged => {}
    }
}

fn apply_viewer_push_preferences(
    document: &mut DocumentMut,
    confirmation: &UserSettingsFieldUpdate<bool>,
    projects: UserSettingsFieldUpdate<std::collections::BTreeSet<ProjectName>>,
) {
    match projects {
        UserSettingsFieldUpdate::Update(projects) => {
            let mut values = toml_edit::Array::new();
            for project in projects {
                values.push(project.as_str());
            }
            document[UserSettingsDocumentKey::ViewerPushNoConfirmationProjects.root()] =
                toml_edit::value(values);
        }
        UserSettingsFieldUpdate::Clear => {
            document.remove(UserSettingsDocumentKey::ViewerPushNoConfirmationProjects.root());
        }
        UserSettingsFieldUpdate::Unchanged => {}
    }
    apply_nested_bool(
        document,
        UserSettingsDocumentKey::ViewerPushConfirmation,
        confirmation,
    );
}

fn apply_root_string<T: ToString>(
    document: &mut DocumentMut,
    key: UserSettingsDocumentKey,
    update: UserSettingsFieldUpdate<T>,
) {
    match update {
        UserSettingsFieldUpdate::Update(value) => {
            set_value(&mut document[key.root()], Value::from(value.to_string()));
        }
        UserSettingsFieldUpdate::Clear => {
            document.remove(key.root());
        }
        UserSettingsFieldUpdate::Unchanged => {}
    }
}

fn apply_nested_bool(
    document: &mut DocumentMut,
    key: UserSettingsDocumentKey,
    update: &UserSettingsFieldUpdate<bool>,
) {
    match update {
        UserSettingsFieldUpdate::Update(value) => {
            set_value(nested_item(document, key), Value::from(*value));
        }
        UserSettingsFieldUpdate::Clear => remove_nested(document, key),
        UserSettingsFieldUpdate::Unchanged => {}
    }
}

fn apply_nested_string<T: ToString>(
    document: &mut DocumentMut,
    key: UserSettingsDocumentKey,
    update: UserSettingsFieldUpdate<T>,
) {
    match update {
        UserSettingsFieldUpdate::Update(value) => {
            set_value(nested_item(document, key), Value::from(value.to_string()));
        }
        UserSettingsFieldUpdate::Clear => remove_nested(document, key),
        UserSettingsFieldUpdate::Unchanged => {}
    }
}

fn nested_item(document: &mut DocumentMut, key: UserSettingsDocumentKey) -> &mut Item {
    let (section, field) = key.nested();
    &mut document.entry(section).or_insert_with(toml_edit::table)[field]
}

fn set_value(item: &mut Item, mut replacement: Value) {
    if let Item::Value(current) = item {
        if same_value(current, &replacement) {
            return;
        }
        *replacement.decor_mut() = current.decor().clone();
    }
    *item = Item::Value(replacement);
}

fn same_value(current: &Value, replacement: &Value) -> bool {
    match (current, replacement) {
        (Value::String(current), Value::String(replacement)) => {
            current.value() == replacement.value()
        }
        (Value::Boolean(current), Value::Boolean(replacement)) => {
            current.value() == replacement.value()
        }
        _ => false,
    }
}

fn remove_nested(document: &mut DocumentMut, key: UserSettingsDocumentKey) {
    let (section, field) = key.nested();
    if let Some(table) = document.get_mut(section).and_then(Item::as_table_mut) {
        table.remove(field);
    } else if let Some(table) = document
        .get_mut(section)
        .and_then(Item::as_inline_table_mut)
    {
        table.remove(field);
    }
}

#[cfg(test)]
mod tests {
    use gtl_application::settings::{UserSettingsFieldUpdate, UserSettingsPatch};
    use gtl_models::{
        paths::ProjectName,
        tags::TagPatternName,
        viewer::{DiffDensity, DiffLayout, RenderOptions, Theme},
    };

    use super::{
        UserSettingsDocument, UserSettingsDocumentEdit, UserSettingsDocumentError,
        UserSettingsDocumentKey, parse_config_project_settings,
    };

    #[test]
    fn key_paths_are_explicit_and_complete() {
        assert_eq!(UserSettingsDocumentKey::Theme.to_string(), "theme");
        assert_eq!(UserSettingsDocumentKey::Layout.to_string(), "layout");
        assert_eq!(UserSettingsDocumentKey::Density.to_string(), "density");
        assert_eq!(
            UserSettingsDocumentKey::PushConfirmation.to_string(),
            "push.confirm"
        );
        assert_eq!(UserSettingsDocumentKey::Projects.to_string(), "projects");
        assert_eq!(
            UserSettingsDocumentKey::ProjectName { index: 3 }.to_string(),
            "projects[3].name"
        );
        assert_eq!(
            UserSettingsDocumentKey::ProjectExcludedFromPushAll { index: 3 }.to_string(),
            "projects[3].excluded_from_push_all"
        );
        let move_left = UserSettingsDocumentKey::TuiKeybinding {
            action: gtl_models::tui_keybindings::TuiKeybindingAction::MoveLeft,
        };
        assert_eq!(move_left.to_string(), "tui_keybindings.move_left");
        assert_eq!(move_left.nested(), ("tui_keybindings", "move_left"));
    }

    #[test]
    fn parse_closes_the_document_over_schema_and_domain_values() {
        let document = UserSettingsDocument::parse(
            br#"
theme = "glacier"
layout = "split"
density = "full"
push = { confirm = false }

[[projects]]
name = "git-tools"
excluded_from_push_all = true
"#
            .to_vec(),
        )
        .unwrap();
        let settings = document.into_viewer_settings().0;

        assert_eq!(settings.theme(), Some(Theme::Glacier));
        assert_eq!(
            settings.viewer_render_options(),
            RenderOptions::new(DiffLayout::Split, DiffDensity::Full)
        );
        assert!(!settings.push_confirmation_required());
        assert!(settings.push_all_exclusions().is_empty());
    }

    #[test]
    fn parse_reports_field_specific_failures_without_stringly_typed_reasons() {
        let error = UserSettingsDocument::parse(b"[push]\nconfirm = \"yes\"\n".to_vec())
            .err()
            .unwrap();

        assert!(matches!(
            error,
            UserSettingsDocumentError::ExpectedBoolean {
                key: UserSettingsDocumentKey::PushConfirmation
            }
        ));
    }

    #[test]
    fn parse_preserves_each_document_failure_category() {
        assert!(matches!(
            UserSettingsDocument::parse(vec![0xff]).err().unwrap(),
            UserSettingsDocumentError::Encoding(_)
        ));
        assert!(matches!(
            UserSettingsDocument::parse(b"theme = {{{\n".to_vec())
                .err()
                .unwrap(),
            UserSettingsDocumentError::TomlSyntax(_)
        ));
        assert!(matches!(
            UserSettingsDocument::parse(b"unknown = true\n".to_vec())
                .err()
                .unwrap(),
            UserSettingsDocumentError::TomlSchema(_)
        ));
        assert!(matches!(
            UserSettingsDocument::parse(b"theme = 3\n".to_vec())
                .err()
                .unwrap(),
            UserSettingsDocumentError::ExpectedString {
                key: UserSettingsDocumentKey::Theme
            }
        ));
        assert!(matches!(
            UserSettingsDocument::parse(b"[diff]\nexclude = [\"md\"]\n".to_vec())
                .err()
                .unwrap(),
            UserSettingsDocumentError::TomlSchema(_)
        ));
        assert!(matches!(
            parse_config_project_settings("[[projects]]\nexcluded_from_push_all = true\n")
                .err()
                .unwrap(),
            UserSettingsDocumentError::MissingField {
                key: UserSettingsDocumentKey::ProjectName { index: 0 }
            }
        ));
        assert!(matches!(
            UserSettingsDocument::parse(b"theme = \"sideways\"\n".to_vec())
                .err()
                .unwrap(),
            UserSettingsDocumentError::InvalidRenderOption {
                key: UserSettingsDocumentKey::Theme,
                ..
            }
        ));
        assert!(matches!(
            parse_config_project_settings("[[projects]]\nname = \"\"\n")
                .err()
                .unwrap(),
            UserSettingsDocumentError::InvalidProjectName {
                key: UserSettingsDocumentKey::ProjectName { index: 0 },
                ..
            }
        ));
        assert!(matches!(
            parse_config_project_settings(
                "[[projects]]\nname = \"same\"\n[[projects]]\nname = \"same\"\n"
            )
            .err()
            .unwrap(),
            UserSettingsDocumentError::DuplicateProjectName {
                key: UserSettingsDocumentKey::Projects,
                ..
            }
        ));
    }

    #[test]
    fn parse_reads_user_tag_patterns_and_the_import_reads_project_ones() {
        let raw = r#"
[tags]
patterns = { bare = "{major}.{minor}.{patch}" }

[[projects]]
name = "example-project"
[projects.tags]
default = "dev"
[projects.tags.patterns]
dev = "{major}.{minor}.{patch}"
release = "release-{major}.{minor}.{patch}"
"#;
        let document = UserSettingsDocument::parse(raw.as_bytes().to_vec()).unwrap();
        let settings = document.into_viewer_settings().0;
        let tag_patterns = settings.tag_patterns();

        let (name, template) = tag_patterns
            .for_project_or_default(&ProjectName::try_from("example-project").unwrap())
            .select(None)
            .unwrap();
        assert_eq!(name.as_ref(), "bare");
        assert_eq!(template.to_string(), "{major}.{minor}.{patch}");
        let entries = parse_config_project_settings(raw).unwrap();
        assert_eq!(entries[0].name.as_str(), "example-project");
        let project_patterns = entries[0].tag_patterns.as_ref().unwrap();
        assert_eq!(project_patterns.select(None).unwrap().0.as_ref(), "dev");
        assert_eq!(
            project_patterns
                .select(Some(&TagPatternName::try_new("release").unwrap()))
                .unwrap()
                .1
                .to_string(),
            "release-{major}.{minor}.{patch}"
        );
    }

    #[test]
    fn parse_reports_each_tag_pattern_failure() {
        assert!(matches!(
            UserSettingsDocument::parse(b"[tags]\ndefault = \"dev\"\n".to_vec())
                .err()
                .unwrap(),
            UserSettingsDocumentError::MissingField {
                key: UserSettingsDocumentKey::DefaultTagPatternTable
            }
        ));
        assert!(matches!(
            UserSettingsDocument::parse(b"[tags]\npatterns = [\"{n}\"]\n".to_vec())
                .err()
                .unwrap(),
            UserSettingsDocumentError::ExpectedTagPatternTable {
                key: UserSettingsDocumentKey::DefaultTagPatternTable
            }
        ));
        assert!(matches!(
            UserSettingsDocument::parse(b"[tags.patterns]\ndev = 3\n".to_vec())
                .err()
                .unwrap(),
            UserSettingsDocumentError::ExpectedTagTemplateString {
                key: UserSettingsDocumentKey::DefaultTagPatternTable,
                ..
            }
        ));
        assert!(matches!(
            UserSettingsDocument::parse(b"[tags.patterns]\ndev = \"release\"\n".to_vec())
                .err()
                .unwrap(),
            UserSettingsDocumentError::InvalidTagTemplate {
                key: UserSettingsDocumentKey::DefaultTagPatternTable,
                ..
            }
        ));
        assert!(matches!(
            parse_config_project_settings(
                r#"
[[projects]]
name = "example-project"
[projects.tags]
default = "release"
patterns = { dev = "{n}" }
"#
            )
            .err()
            .unwrap(),
            UserSettingsDocumentError::InvalidTagPatternSet {
                key: UserSettingsDocumentKey::ProjectTagPatterns { index: 0 },
                ..
            }
        ));
        assert!(matches!(
            UserSettingsDocument::parse(b"[tags]\npatterns = {}\n".to_vec())
                .err()
                .unwrap(),
            UserSettingsDocumentError::InvalidTagPatternSet {
                key: UserSettingsDocumentKey::DefaultTagPatterns,
                ..
            }
        ));
        let error = UserSettingsDocument::parse(b"[tags.patterns]\ndev = \"{n}{n}\"\n".to_vec())
            .err()
            .unwrap();
        assert_eq!(
            error.to_string(),
            "`tags.patterns` entry `dev` is invalid: tag template places two slots without a literal between them"
        );
    }

    #[test]
    fn equal_explicit_scalar_is_an_exact_no_op() {
        let document = UserSettingsDocument::parse(b"theme = 'dark'\n".to_vec()).unwrap();
        let patch = UserSettingsPatch {
            theme: UserSettingsFieldUpdate::Update(Theme::Dark),
            ..UserSettingsPatch::default()
        };

        assert!(matches!(
            document.apply(patch),
            UserSettingsDocumentEdit::Unchanged
        ));
    }

    #[test]
    fn typed_patch_handles_inline_tables_and_preserves_an_equal_scalar() {
        let document =
            UserSettingsDocument::parse(b"theme = 'dark'\npush = { confirm = true }\n".to_vec())
                .unwrap();
        let patch = UserSettingsPatch {
            theme: UserSettingsFieldUpdate::Update(Theme::Dark),
            push_confirmation_required: UserSettingsFieldUpdate::Clear,
            ..UserSettingsPatch::default()
        };

        let edit = document.apply(patch);
        assert!(matches!(&edit, UserSettingsDocumentEdit::Changed(_)));
        let UserSettingsDocumentEdit::Changed(raw) = edit else {
            return;
        };
        assert!(raw.contains("theme = 'dark'"));
        assert!(raw.contains("push = {}"));
    }
}
