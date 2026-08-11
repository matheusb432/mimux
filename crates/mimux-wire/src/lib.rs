//! Shared HTTP and terminal-control types, including `OpenAPI` schemas for HTTP types.

pub mod error;
pub mod files;
pub mod profiles;
pub mod projects;
pub mod terminal;

pub use error::ApiErrorBody;
pub use files::{
    FileAccessRootDto, FileEntryDto, FileEntryKindDto, FileListingV1Dto, FileListingV2Dto,
};
pub use mimux_models::ProjectMoveDirection;
pub use profiles::{
    AddProfileProjectsRequest, CreateProfileApiError, CreateProfileRequest, GetProfilesApiError,
    MoveProfileProjectRequest, ProfileDto, ProfilesDto, ProjectAppearanceDto,
    SetActiveProfileRequest, SetProfileFileAccessRequest, SetProfileProjectAppearanceRequest,
};
pub use projects::ProjectDto;
