use mimux_client::{
    MimuxClient,
    streamed_upload::{StreamedUpload, UploadProgress},
};

use super::{UploadAttemptError, UploadDestination};
use crate::shared::grpc::RequestError;

/// Returns the uploaded file's path.
pub(super) async fn upload_file(
    grpc_client: &MimuxClient,
    destination: &UploadDestination,
    file_name: &str,
    file: &web_sys::File,
    size_bytes: u64,
    on_progress: impl FnMut(UploadProgress) + 'static,
) -> Result<String, UploadAttemptError> {
    let directory_path = destination.path().as_path().to_string_lossy().into_owned();
    if let UploadDestination::Project { project_id, .. } = destination {
        let upload = StreamedUpload::upload_project_file(
            project_id.to_string(),
            directory_path,
            file_name.to_owned(),
            size_bytes,
        )?;
        let response = grpc_client
            .send_streamed_upload(&upload, file, on_progress)
            .await
            .map_err(RequestError::from)?;
        return Ok(response.path);
    }
    let upload = StreamedUpload::upload_file(directory_path, file_name.to_owned(), size_bytes)?;
    let response = grpc_client
        .send_streamed_upload(&upload, file, on_progress)
        .await
        .map_err(RequestError::from)?;
    Ok(response.path)
}
