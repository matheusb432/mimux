//! Shared HTTP and terminal-control DTOs. Pure serde only - no I/O.

pub mod files;
pub mod profiles;
pub mod projects;
pub mod terminal;

pub use files::{
    FileAccessRootDto, FileEntryDto, FileEntryKindDto, FileErrorDto, FileListingV1Dto,
    FileListingV2Dto,
};
pub use profiles::{
    AddProfileProjectsRequest, CreateProfileRequest, MoveProfileProjectRequest, ProfileDto,
    ProfilesDto, ProjectAppearanceDto, ProjectMoveDirection, SetActiveProfileRequest,
    SetProfileFileAccessRequest, SetProfileProjectAppearanceRequest,
};
pub use projects::ProjectDto;
