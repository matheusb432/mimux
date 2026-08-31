use mimux_client::{MimuxClient, request};
use mimux_wire::v1::{FileEntryKind, ListDirectoryRequest, list_directory_request};

use crate::shared::grpc::RequestError;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ProjectDirectory {
    pub(crate) path: String,
    pub(crate) parent: Option<String>,
    pub(crate) child_directories: Vec<String>,
}

pub(crate) async fn list_project_directory(
    grpc_client: &MimuxClient,
    path: String,
) -> Result<ProjectDirectory, RequestError> {
    let listing = grpc_client
        .files()
        .list_directory(request(ListDirectoryRequest {
            target: Some(list_directory_request::Target::AbsolutePath(path)),
        }))
        .await?
        .into_inner()
        .directory
        .ok_or_else(RequestError::invalid_response)?;

    let child_directories = listing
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
        path: listing.path,
        parent: listing.parent,
        child_directories,
    })
}
