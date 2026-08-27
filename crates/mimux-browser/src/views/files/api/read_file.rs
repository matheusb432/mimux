use std::rc::Rc;

use leptos::prelude::*;
use mimux_client::{MimuxClient, request};
use mimux_wire::v1::ReadFileRequest;

use crate::shared::grpc::{EndpointApiError, endpoint_error};

#[derive(Clone, Debug)]
pub(in crate::views::files) struct FileContent {
    content_type: String,
    bytes: Vec<u8>,
}

impl FileContent {
    pub(in crate::views::files) fn content_type(&self) -> &str {
        &self.content_type
    }

    pub(in crate::views::files) fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub(in crate::views::files) fn text_lossy(&self) -> Option<String> {
        is_text_content(&self.content_type)
            .then(|| String::from_utf8_lossy(&self.bytes).into_owned())
    }
}

pub(in crate::views::files) type ReadFileRequestError = EndpointApiError;
pub(in crate::views::files) type ReadFileResource =
    LocalResource<Result<Rc<FileContent>, ReadFileRequestError>>;

pub(in crate::views::files) fn use_read_file(path: String) -> ReadFileResource {
    let grpc_client = expect_context::<MimuxClient>();
    LocalResource::new(move || {
        let grpc_client = grpc_client.clone();
        let path = path.clone();
        async move { read_file(&grpc_client, path).await.map(Rc::new) }
    })
}

async fn read_file(
    grpc_client: &MimuxClient,
    path: String,
) -> Result<FileContent, ReadFileRequestError> {
    let response = grpc_client
        .files()
        .read_file(request(ReadFileRequest { path }))
        .await
        .map_err(endpoint_error)?
        .into_inner();
    Ok(FileContent {
        content_type: response.content_type,
        bytes: response.data,
    })
}

fn is_text_content(content_type: &str) -> bool {
    let essence = content_type.split(';').next().unwrap_or("").trim();
    essence.starts_with("text/")
        || essence.ends_with("+json")
        || essence.ends_with("+xml")
        || matches!(
            essence,
            "application/json"
                | "application/xml"
                | "application/javascript"
                | "application/toml"
                | "application/x-sh"
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_content_covers_text_json_xml_and_charset_params() {
        assert!(is_text_content("text/plain; charset=utf-8"));
        assert!(is_text_content("text/markdown"));
        assert!(is_text_content("application/json"));
        assert!(is_text_content("image/svg+xml"));
        assert!(!is_text_content("application/octet-stream"));
        assert!(!is_text_content("image/png"));
        assert!(!is_text_content("application/pdf"));
    }
}
