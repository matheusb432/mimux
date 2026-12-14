//! Shared entities and value objects without runtime or I/O dependencies.

pub mod agents;
pub mod android_app;
pub mod appearance_icons;
pub mod apps;
pub mod ask;
pub mod build_delivery;
pub mod caller_session_environment;
pub mod claude_usage;
pub mod cmd_palette;
pub mod connections;
pub mod details;
pub mod file_preview;
pub mod files;
mod fuzzy_match;
pub mod ghostty;
pub mod host_path;
pub mod patch_field;
pub mod phone_card;
pub mod phone_computer_list;
pub mod phone_relay;
pub mod profile_terminal_tabs;
pub mod profiles;
pub mod project;
pub mod push_notifications;
pub mod quake;
pub mod resource_monitors;
pub mod rgb_color;
pub mod server_log;
pub mod set_field;
pub mod sleep_hold;
pub mod system_settings;
pub mod task_session;
pub mod task_tracker;
pub mod terminal;
pub mod terminal_action;
pub mod terminal_activity;
pub mod terminal_catalog;
pub mod terminal_controls;
pub mod terminal_keybar;
pub mod terminal_layout;
mod text;
pub mod unknown_entries;
pub mod wake_on_lan;
pub mod workspace;

pub use cmd_palette::{
    CMD_PALETTE_MENU_ENTRIES_MAX, CMD_PALETTE_MENUS_PER_GRAPH_MAX, CmdPaletteMenu,
    CmdPaletteMenuGraph, CmdPaletteMenuGraphError, CmdPaletteMenuGraphRead, CmdPaletteMenuId,
    CmdPaletteMenuIdError, CmdPaletteMenuPlacementOption, CmdPaletteMenuTarget,
};
pub use files::{
    FILE_SEARCH_QUERY_CHARACTERS_MAX, FileSearchMatch, FileSearchMatchKind, FileSearchMatcher,
    FileSearchQuery, FileSearchQueryError, RECENT_FILES_MAX, RecentFilePath, RecentFilePathError,
    RecentFiles, RecentFilesError, UploadDirectoryPath, UploadDirectoryPathError, UploadFileBytes,
    UploadFileBytesError, UploadFileName, UploadFileNameError,
};
pub use patch_field::PatchField;
pub use profile_terminal_tabs::{
    PROFILE_TERMINAL_TABS_MAX, ProfileTerminalTab, ProfileTerminalTabs, ProfileTerminalTabsError,
    reorder_sessions_in_place,
};
pub use profiles::{
    PROFILE_PROJECTS_MAX, Profile, ProfileError, ProfileFileFilter, ProfileFileFilterError,
    ProfileId, ProfileIdError, ProfileName, ProfileNameError, ProfileProject, ProfileProjectsDraft,
    ProfileProjectsDraftError, ProjectBeside, ProjectMoveDirection, move_project_beside,
};
pub use project::{
    Project, ProjectAppearance, ProjectColor, ProjectFileIgnoreMode, ProjectFileIgnoreModeError,
    ProjectIcon, ProjectIconError, ProjectId, ProjectIdError, ProjectMuxSessionName,
    ProjectMuxSessionNameError, ProjectName, ProjectNameError, ProjectPath, ProjectPathError,
    ProjectPushNotifications, ProjectPushNotificationsError, ProjectResume, ProjectStatus,
    VIEWABLE_FILE_EXTENSIONS_MAX, ViewableFileExtension, ViewableFileExtensionError,
    ViewableFileExtensions, ViewableFileExtensionsError,
    catalogue::{
        PROJECT_GROUPS_MAX, ProjectAffiliation, ProjectAffiliationError, ProjectBuildDelivery,
        ProjectBuildDeliveryError, ProjectGitRemote, ProjectGitRemoteError, ProjectGroupName,
        ProjectGroupNameError, ProjectGroups, ProjectGroupsError, ProjectPauseSelector,
        ProjectPauseSelectorError,
    },
    changes::ProjectChanges,
    checkout::{
        PROJECT_EXPORT_DIRECTORY_NAME, ProjectArchiveCompressionLevel,
        ProjectArchiveCompressionLevelError, ProjectCheckoutSelection,
        ProjectCheckoutSelectionError, ProjectCloneStep, find_managed_project_containing,
        find_managed_project_for_directory, full_export_file_name, full_export_member_name,
        project_archive_file_name, select_clone_projects, select_full_export_projects,
        select_managed_project,
    },
    new_project::NewProject,
    quick_read::{ProjectQuickReadMode, ProjectQuickReadModeError, ProjectQuickReadPolicy},
    reference::{ProjectReference, ProjectReferenceError},
    session_index::{ProjectSessionIndex, find_project_session_owner},
    update_warnings::{ProjectUpdateWarning, ProjectUpdateWarnings},
};
pub use push_notifications::{
    PUSH_SUBSCRIPTIONS_MAX, PushAppOrigin, PushAppOriginError, PushKeyError, PushNotification,
    PushSubscription, PushSubscriptionEndpoint, PushSubscriptionEndpointError, PushTarget,
    PushTargets, PushVapidContact, PushVapidContactError, PushVapidKeyPair,
};
pub use set_field::SetField;
pub use system_settings::{
    FileIconTheme, FileIconThemeError, SystemSettings, TerminalMultiplexer, TerminalShellLifecycle,
    TerminalShellLifecycleError, TerminalTabTitleMode, TerminalTabTitleModeError,
};
pub use terminal::{
    GatewayMachine, HostSession, LocalNetwork, MachineName, NetworkInterfaceName,
    NetworkInterfaceNameError, REMOTE_HOST_WAKE_CHECK_INTERVAL, REMOTE_HOST_WAKE_DURATION_USUAL,
    REMOTE_HOST_WAKE_WAIT_MAX, RemoteHost, RemoteHostConnection, RemoteHostConnectionError,
    RemoteHostError, RemoteHostFailureKind, RemoteHostLanProbe, RemoteHostListing,
    RemoteHostPowerChange, RemoteHostPowerChangeKind, RemoteHostPowerDown, RemoteHostSessions,
    RemoteHostShutdownKind, RemoteHostSignOfLife, RemoteHostSignals, RemoteHostSleepReason,
    RemoteHostSleepRecord, RemoteHostSleepRecordError, RemoteHostTailnet, RemoteHostTailnetPeer,
    RemoteHostTailnetPing, RemoteHostTime, RemoteHostUnavailable, RemoteHostUnavailableCause,
    RemoteHostWake, RemoteHostWakeProgress, RemoteHostWakeRefusal, RemoteHostWakeTarget,
    RemoteHostWakeTargets, RemoteHostWakeTargetsError, ScratchSessionBase, ScratchSessionBaseError,
    SessionName, SessionNameError, remote_host_waker, terminal_control_byte,
};
pub use terminal_action::{
    TERMINAL_ACTIONS_MAX, TerminalAction, TerminalActionAppearance, TerminalActionCatalog,
    TerminalActionConfiguration, TerminalActionDefinition, TerminalActionIcon,
    TerminalActionIconError, TerminalActionId, TerminalActionIdError, TerminalActionKind,
    TerminalActionKindError, TerminalActionLabel, TerminalActionLabelError,
    TerminalActionPlacement, TerminalActionPlacementError, TerminalActionPlacements,
    TerminalActionText, TerminalActionTextError, TerminalBuiltInAction, TerminalBuiltInActionError,
    TerminalKeyCombination, TerminalKeyCombinationError, TerminalKeyCombinationKey,
    TerminalKeyCombinationKeyError, TerminalKeyCombinationModifier,
    TerminalKeyCombinationModifierError, TerminalNamedKey, TerminalPrintableKey,
    TerminalTextAction, UnsupportedTerminalAction,
};
pub use terminal_keybar::{
    TERMINAL_KEYBAR_ACTIONS_MAX, TerminalKeybarConfiguration, TerminalKeybarConfigurationError,
};
