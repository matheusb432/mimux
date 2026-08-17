use mimux_wire::{UploadFileApiError, UploadedFileDto};
use percent_encoding::utf8_percent_encode;

use crate::shared::{
    http::{client_api_error::EndpointApiError, http_client::HttpClient},
    url::URI_COMPONENT,
};

pub(in crate::views::files) type UploadFileRequestError = EndpointApiError<UploadFileApiError>;

pub(in crate::views::files) async fn upload_file(
    http_client: &HttpClient,
    directory: &str,
    file_name: &str,
    bytes: Vec<u8>,
) -> Result<UploadedFileDto, UploadFileRequestError> {
    let form = reqwest::multipart::Form::new().part(
        "file",
        reqwest::multipart::Part::bytes(bytes).file_name(file_name.to_owned()),
    );
    http_client
        .post_multipart_json_with_api_error(&upload_file_path(directory), form)
        .await
}

fn upload_file_path(directory: &str) -> String {
    format!(
        "/fs/upload?path={}",
        utf8_percent_encode(directory, URI_COMPONENT)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upload_path_carries_the_exact_encoded_directory() {
        assert_eq!(
            upload_file_path("/home/u/my files"),
            "/fs/upload?path=%2Fhome%2Fu%2Fmy%20files",
        );
    }
}
