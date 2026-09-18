use mimux_client::{MimuxClient, request};
use mimux_models::ProjectPath;
use mimux_wire::pb::{FileEntryKind, HomeDirectory, ListDirectoryRequest, list_directory_request};

use crate::shared::grpc::RequestError;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ProjectDirectory {
    pub(crate) path: String,
    pub(crate) parent: Option<String>,
    pub(crate) child_directories: Vec<String>,
}

pub(crate) async fn list_project_directory(
    grpc_client: &MimuxClient,
    path: Option<ProjectPath>,
) -> Result<ProjectDirectory, RequestError> {
    let target = path.map_or_else(
        || list_directory_request::Target::Home(HomeDirectory {}),
        |path| list_directory_request::Target::AbsolutePath(path.to_string()),
    );
    let mut page_token = None;
    let mut child_directories = Vec::new();
    for _ in 0..200 {
        let listing = grpc_client
            .files()
            .list_directory(request(ListDirectoryRequest {
                target: Some(target.clone()),
                page_size: 500,
                page_token,
                show_hidden_files: true,
            }))
            .await?
            .into_inner()
            .directory
            .ok_or_else(RequestError::invalid_response)?;
        let mut has_files = false;
        for entry in listing.entries {
            let kind = FileEntryKind::try_from(entry.kind)
                .map_err(|_| RequestError::invalid_response())?;
            if matches!(
                kind,
                FileEntryKind::Directory | FileEntryKind::SymlinkDirectory
            ) {
                child_directories.push(entry.name);
            } else {
                has_files = true;
            }
        }
        if has_files || listing.next_page_token.is_none() {
            return Ok(ProjectDirectory {
                path: listing.path,
                parent: listing.parent,
                child_directories,
            });
        }
        page_token = listing.next_page_token;
    }
    Err(RequestError::invalid_response())
}
