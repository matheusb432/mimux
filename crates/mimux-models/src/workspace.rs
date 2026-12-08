//! Core's records in the replica module: the aggregates both boxes replicate, the identities they
//! share, and how a join matches them by name.

mod record;
mod replacement;
mod shared_id;

pub use record::{
    CmdPaletteMenuEntryValue, CmdPaletteMenuNodeValue, CmdPaletteMenuValue,
    PairedDevicePasscodeSecretsValue, PairedDevicePasscodeValue, PairedDeviceValue,
    ProfileOrderValue, ProfileProjectsValue, ProfileValue, ProjectTabValue, ProjectTabsValue,
    ProjectValue, SystemSettingsValue, TerminalActionPayloadValue, TerminalActionReference,
    TerminalActionValue, TerminalBuiltInActionValue, TerminalControlPlacementValue,
    TerminalControlReference, TerminalControlsValue, TerminalControlsVariantValue,
    TerminalKeybarValue, TerminalLayoutValue, TerminalToolLayoutValue, TerminalWidgetControlValue,
    WorkspaceRecord, WorkspaceRecordError, WorkspaceRecordId, WorkspaceRecordIdError,
    WorkspaceRecordKind, WorkspaceRecordValue,
};
pub use replacement::{
    WorkspaceIdentities, WorkspaceJoinMatch, WorkspaceLiveRecord, match_identities,
    match_live_identities, match_workspace, translate_id, translate_value,
};
pub use shared_id::{ProfileSharedId, SharedId, SharedIdError};
