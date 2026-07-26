//! Shared HTTP and terminal-control DTOs. Pure serde only - no I/O.

pub mod files;
pub mod projects;
pub mod tab_profiles;
pub mod terminal;

pub use files::{
    FileAccessRootDto, FileEntryDto, FileEntryKindDto, FileErrorDto, FileListingV1Dto,
    FileListingV2Dto,
};
pub use projects::ProjectDto;
pub use tab_profiles::{
    AddProfileTabsRequest, CreateTabProfileRequest, MoveTabProfileTabRequest,
    SetActiveTabProfileRequest, SetTabProfileFileAccessRequest, TabMoveDirection, TabProfileDto,
    TabProfilesDto,
};
