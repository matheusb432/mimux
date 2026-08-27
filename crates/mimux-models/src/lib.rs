//! Shared entities and value objects without runtime or I/O dependencies.

pub mod cmd_palette;
pub mod files;
pub mod profiles;
pub mod project;
pub mod terminal;

pub use cmd_palette::{
    CMD_PALETTE_ACTIONS_MAX, CMD_PALETTE_MENU_ENTRIES_MAX, CMD_PALETTE_MENUS_PER_PROFILE_MAX,
    CmdPaletteAction, CmdPaletteActionConfiguration, CmdPaletteActionDefinition,
    CmdPaletteActionId, CmdPaletteActionIdError, CmdPaletteActionKind, CmdPaletteActionKindError,
    CmdPaletteActionText, CmdPaletteActionTextError, CmdPaletteBuiltInAction,
    CmdPaletteBuiltInActionError, CmdPaletteIcon, CmdPaletteIconError, CmdPaletteItemLabel,
    CmdPaletteItemLabelError, CmdPaletteKeypress, CmdPaletteKeypressError, CmdPaletteKeypressKey,
    CmdPaletteKeypressKeyError, CmdPaletteKeypressModifier, CmdPaletteKeypressModifierError,
    CmdPaletteMenu, CmdPaletteMenuGraph, CmdPaletteMenuGraphError, CmdPaletteMenuId,
    CmdPaletteMenuIdError, CmdPaletteMenuTarget, ProfileCmdPalette, ProfileCmdPaletteError,
};
pub use files::{
    UploadDirectoryPath, UploadDirectoryPathError, UploadFileBytes, UploadFileBytesBuilder,
    UploadFileBytesError, UploadFileName, UploadFileNameError,
};
pub use profiles::{
    Profile, ProfileError, ProfileFileFilter, ProfileFileFilterError, ProfileName,
    ProfileNameError, ProfileProject, Profiles, ProfilesError, ProjectAppearance, ProjectIcon,
    ProjectIconError, ProjectMoveDirection,
};
pub use project::{
    PROJECT_TMUX_SESSIONS_MAX, Project, ProjectColor, ProjectColorError, ProjectId, ProjectIdError,
    ProjectMuxSessionName, ProjectMuxSessionNameError, ProjectMuxSessions, ProjectMuxSessionsError,
    ProjectName, ProjectNameError, ProjectPath, ProjectPathError, ProjectStatus,
};
pub use terminal::{SessionName, SessionNameError, terminal_control_byte};
