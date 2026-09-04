//! Shared entities and value objects without runtime or I/O dependencies.

pub mod cmd_palette;
pub mod files;
pub mod profile_terminal_tabs;
pub mod profiles;
pub mod project;
pub mod rgb_color;
pub mod system_settings;
pub mod terminal;

pub use cmd_palette::{
    CMD_PALETTE_ACTIONS_MAX, CMD_PALETTE_MENU_ENTRIES_MAX, CMD_PALETTE_MENUS_PER_PROFILE_MAX,
    CmdPaletteAction, CmdPaletteActionConfiguration, CmdPaletteActionDefinition,
    CmdPaletteActionId, CmdPaletteActionIdError, CmdPaletteActionKind, CmdPaletteActionKindError,
    CmdPaletteActionPlacement, CmdPaletteActionPlacementError, CmdPaletteActionProfilePlacement,
    CmdPaletteActionProfilePlacementError, CmdPaletteActionText, CmdPaletteActionTextError,
    CmdPaletteIcon, CmdPaletteIconError, CmdPaletteItemLabel, CmdPaletteItemLabelError,
    CmdPaletteKeypress, CmdPaletteKeypressError, CmdPaletteKeypressKey, CmdPaletteKeypressKeyError,
    CmdPaletteKeypressModifier, CmdPaletteKeypressModifierError, CmdPaletteMenu,
    CmdPaletteMenuGraph, CmdPaletteMenuGraphError, CmdPaletteMenuId, CmdPaletteMenuIdError,
    CmdPaletteMenuPlacementOption, CmdPaletteMenuTarget, CmdPaletteTextAction,
    PROFILE_KEYBAR_ACTIONS_MAX, ProfileKeybarConfiguration, ProfileKeybarConfigurationError,
    TerminalActionTarget, TerminalBuiltInAction, TerminalBuiltInActionError,
};
pub use files::{
    FILE_SEARCH_QUERY_CHARACTERS_MAX, FileSearchMatch, FileSearchMatchKind, FileSearchMatcher,
    FileSearchQuery, FileSearchQueryError, RECENT_FILES_MAX, RecentFilePath, RecentFilePathError,
    RecentFiles, RecentFilesError, UploadDirectoryPath, UploadDirectoryPathError, UploadFileBytes,
    UploadFileBytesBuilder, UploadFileBytesError, UploadFileName, UploadFileNameError,
};
pub use profile_terminal_tabs::{
    PROFILE_TERMINAL_TABS_MAX, ProfileTerminalTab, ProfileTerminalTabs, ProfileTerminalTabsError,
};
pub use profiles::{
    Profile, ProfileError, ProfileFileFilter, ProfileFileFilterError, ProfileId, ProfileIdError,
    ProfileName, ProfileNameError, ProfileProject, ProjectMoveDirection,
};
pub use project::{
    PROJECT_TMUX_SESSIONS_MAX, Project, ProjectAppearance, ProjectColor, ProjectFileIgnoreMode,
    ProjectFileIgnoreModeError, ProjectIcon, ProjectIconError, ProjectId, ProjectIdError,
    ProjectMuxSessionName, ProjectMuxSessionNameError, ProjectName, ProjectNameError, ProjectPath,
    ProjectPathError, ProjectStatus, VIEWABLE_FILE_EXTENSIONS_MAX, ViewableFileExtension,
    ViewableFileExtensionError, ViewableFileExtensions, ViewableFileExtensionsError,
};
pub use system_settings::{
    FileIconTheme, FileIconThemeError, SystemSettings, TerminalShellLifecycle,
    TerminalShellLifecycleError,
};
pub use terminal::{SessionName, SessionNameError, terminal_control_byte};
