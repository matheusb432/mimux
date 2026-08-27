use mimux_client::{MimuxClient, request};
use mimux_wire::v1::{FileEntryKind, GetFileListingRequest, file_listing};

use crate::shared::grpc::{EndpointApiError, invalid_response};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ProjectDirectory {
    pub(crate) path: String,
    pub(crate) parent: Option<String>,
    pub(crate) child_directories: Vec<String>,
}

pub(crate) async fn list_project_directory(
    grpc_client: &MimuxClient,
    path: String,
) -> Result<ProjectDirectory, EndpointApiError> {
    let listing = grpc_client
        .files()
        .get_file_listing(request(GetFileListingRequest { path: Some(path) }))
        .await?
        .into_inner()
        .listing
        .and_then(|listing| listing.value)
        .ok_or_else(invalid_response)?;
    let file_listing::Value::Directory(directory) = listing else {
        return Err(invalid_response());
    };

    let child_directories = directory
        .entries
        .into_iter()
        .filter_map(|entry| {
            let kind = FileEntryKind::try_from(entry.kind).ok()?;
            matches!(
                kind,
                FileEntryKind::Directory | FileEntryKind::SymlinkDirectory
            )
            .then_some(entry.name)
        })
        .collect();
    Ok(ProjectDirectory {
        path: directory.path,
        parent: directory.parent,
        child_directories,
    })
}
