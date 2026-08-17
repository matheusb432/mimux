//! Shared HTTP and terminal-control types, including `OpenAPI` schemas for HTTP types.

pub mod cmd_palette;
pub mod error;
pub mod files;
pub mod profiles;
pub mod projects;
pub mod terminal;

pub use cmd_palette::{
    CmdPaletteActionDefinitionDto, CmdPaletteActionDto, CmdPaletteActionRequest,
    CmdPaletteActionsDto, CmdPaletteMenuDraftDto, CmdPaletteMenuDraftTargetDto, CmdPaletteMenuDto,
    CmdPaletteMenuTargetDto, CreateCmdPaletteActionApiError, DeleteCmdPaletteActionApiError,
    GetCmdPaletteActionsApiError, GetProfileCmdPaletteApiError, ProfileCmdPaletteDto,
    ProfileCmdPaletteDtoError, ReplaceProfileCmdPaletteApiError, ReplaceProfileCmdPaletteRequest,
    ReplaceProfileCmdPaletteRequestError, UpdateCmdPaletteActionApiError,
};
pub use error::ApiErrorBody;
pub use files::{
    FileEntryDto, FileEntryKindDto, FileListingDto, ListFilesApiError, ProfileFileFilterRootDto,
    ReadFileApiError, UploadFileApiError, UploadFileConstraintsDto, UploadFileRequest,
    UploadedFileDto,
};
pub use mimux_models::ProjectMoveDirection;
pub use profiles::{
    AddProfileProjectsApiError, AddProfileProjectsRequest, CreateProfileApiError,
    CreateProfileRequest, DeleteProfileApiError, DeleteProfileProjectApiError, GetProfilesApiError,
    MoveProfileProjectApiError, MoveProfileProjectRequest, ProfileDto, ProfilesDto,
    ProjectAppearanceDto, SetActiveProfileApiError, SetActiveProfileRequest,
    SetProfileFileFilterApiError, SetProfileFileFilterRequest, SetProfileProjectAppearanceApiError,
    SetProfileProjectAppearanceRequest,
};
pub use projects::{ListProjectsApiError, ProjectDto};
