use mimux_client::{MimuxClient, upload_request};
use mimux_wire::v1::UploadFileRequest;

use crate::shared::grpc::{EndpointApiError, endpoint_error};

pub(in crate::views::files) type UploadFileRequestError = EndpointApiError;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::views::files) struct UploadedFile {
    pub(in crate::views::files) path: String,
    pub(in crate::views::files) size: u64,
}

pub(in crate::views::files) async fn upload_file(
    grpc_client: &MimuxClient,
    directory: &str,
    file_name: &str,
    bytes: Vec<u8>,
) -> Result<UploadedFile, UploadFileRequestError> {
    let response = grpc_client
        .files()
        .upload_file(upload_request(UploadFileRequest {
            directory_path: directory.to_owned(),
            file_name: file_name.to_owned(),
            data: bytes,
        }))
        .await
        .map_err(endpoint_error)?
        .into_inner();
    Ok(UploadedFile {
        path: response.path,
        size: response.size_bytes,
    })
}
