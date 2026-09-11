use mimux_client::{MimuxClient, upload_request};
use mimux_wire::pb::{UploadFileRequest, UploadProjectFileRequest};

use super::UploadDestination;
use crate::shared::grpc::RequestError;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct UploadedFile {
    pub(crate) path: String,
    pub(crate) size: u64,
}

pub(crate) async fn upload_file(
    grpc_client: &MimuxClient,
    destination: &UploadDestination,
    file_name: &str,
    bytes: Vec<u8>,
) -> Result<UploadedFile, RequestError> {
    if let UploadDestination::Project { project_id, path } = destination {
        let size = u64::try_from(bytes.len()).map_err(|_| RequestError::invalid_response())?;
        let response = grpc_client
            .files()
            .upload_project_file(upload_request(UploadProjectFileRequest {
                project_id: project_id.to_string(),
                directory_path: path.as_path().to_string_lossy().into_owned(),
                file_name: file_name.to_owned(),
                data: bytes,
            }))
            .await?
            .into_inner();
        return Ok(UploadedFile {
            path: response.path,
            size,
        });
    }
    let response = grpc_client
        .files()
        .upload_file(upload_request(UploadFileRequest {
            directory_path: destination.path().as_path().to_string_lossy().into_owned(),
            file_name: file_name.to_owned(),
            data: bytes,
        }))
        .await?
        .into_inner();
    Ok(UploadedFile {
        path: response.path,
        size: response.size_bytes,
    })
}
