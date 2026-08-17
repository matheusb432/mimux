use mimux_wire::{
    AddProfileProjectsApiError, ApiErrorBody, CreateCmdPaletteActionApiError,
    CreateProfileApiError, DeleteCmdPaletteActionApiError, DeleteProfileApiError,
    DeleteProfileProjectApiError, GetCmdPaletteActionsApiError, GetProfileCmdPaletteApiError,
    GetProfilesApiError, ListFilesApiError, ListProjectsApiError, MoveProfileProjectApiError,
    ReadFileApiError, ReplaceProfileCmdPaletteApiError, SetActiveProfileApiError,
    SetProfileFileFilterApiError, SetProfileProjectAppearanceApiError,
    UpdateCmdPaletteActionApiError, UploadFileApiError,
};
use utoipa::OpenApi;

#[derive(OpenApi)]
#[openapi(
    info(
        title = "Mimux API",
        description = "Lists managed projects and profiles and provides file operations."
    ),
    tags(
        (name = "files", description = "File listing, reading, and upload."),
        (name = "cmd-palette-actions", description = "Reusable terminal actions and profile-owned menu graphs."),
        (name = "projects", description = "Managed project discovery."),
        (name = "profiles", description = "Profile lifecycle, selection, and project configuration.")
    ),
    components(schemas(
        ApiErrorBody,
        AddProfileProjectsApiError,
        CreateCmdPaletteActionApiError,
        CreateProfileApiError,
        DeleteCmdPaletteActionApiError,
        DeleteProfileApiError,
        DeleteProfileProjectApiError,
        GetCmdPaletteActionsApiError,
        GetProfileCmdPaletteApiError,
        GetProfilesApiError,
        ListFilesApiError,
        ListProjectsApiError,
        MoveProfileProjectApiError,
        ReadFileApiError,
        ReplaceProfileCmdPaletteApiError,
        SetActiveProfileApiError,
        SetProfileFileFilterApiError,
        SetProfileProjectAppearanceApiError,
        UpdateCmdPaletteActionApiError,
        UploadFileApiError
    ))
)]
pub(crate) struct ApiDoc;

pub(crate) fn base_document() -> utoipa::openapi::OpenApi {
    ApiDoc::openapi()
}
