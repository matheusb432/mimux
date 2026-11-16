//! The workspace both boxes replicate: its records, their identities and versions, and the
//! cursors that follow a peer's changes.

mod peer;
mod record;
mod replacement;
mod shared_id;
mod sync;
mod version;

pub use peer::WorkspacePeerState;
pub use record::{
    CmdPaletteMenuEntryValue, CmdPaletteMenuNodeValue, CmdPaletteMenuValue, PairedDeviceValue,
    ProfileOrderValue, ProfileProjectsValue, ProfileValue, ProjectTabValue, ProjectTabsValue,
    ProjectValue, SystemSettingsValue, TerminalActionPayloadValue, TerminalActionReference,
    TerminalActionValue, TerminalBuiltInActionValue, TerminalControlPlacementValue,
    TerminalControlReference, TerminalControlsValue, TerminalControlsVariantValue,
    TerminalKeybarValue, TerminalLayoutValue, TerminalWidgetControlValue, WorkspaceRecord,
    WorkspaceRecordError, WorkspaceRecordId, WorkspaceRecordIdError, WorkspaceRecordKind,
    WorkspaceRecordValue,
};
pub use replacement::{
    WorkspaceIdentities, WorkspaceLiveRecord, WorkspaceReplacement, WorkspaceReplacementKind,
    copy_only_records, match_identities, match_live_identities, replace_workspace, translate_id,
    translate_value,
};
pub use shared_id::{ProfileSharedId, SharedId, SharedIdError};
pub use sync::{
    EncodedWorkspaceRecord, UnreadWorkspaceRecord, WorkspaceAnnouncement, WorkspaceCursor,
    WorkspaceRecordPage, WorkspaceRecordPageError, WorkspaceStoreIncarnation,
    WorkspaceSyncRevision,
};
pub use version::{WORKSPACE_CLOCK_LEAD_MAX, WorkspaceHlc, WorkspaceVersion};
