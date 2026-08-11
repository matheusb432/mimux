use mimux_wire::{ApiErrorBody, CreateProfileApiError, GetProfilesApiError};
use utoipa::OpenApi;

#[derive(OpenApi)]
#[openapi(
    info(
        title = "Mimux API",
        description = "Lists managed projects and profiles and provides profile-scoped file access."
    ),
    tags(
        (name = "files", description = "Profile-scoped file listing and reading."),
        (name = "projects", description = "Managed project discovery."),
        (name = "profiles", description = "Profile lifecycle, selection, and project configuration.")
    ),
    components(schemas(
        ApiErrorBody,
        CreateProfileApiError,
        GetProfilesApiError
    ))
)]
pub(crate) struct ApiDoc;

pub(crate) fn base_document() -> utoipa::openapi::OpenApi {
    ApiDoc::openapi()
}
