use leptos::prelude::*;
use mimux_wire::ApiErrorBody;
use percent_encoding::utf8_percent_encode;

use super::check_files_api_compatibility::accept_response;
use crate::shared::{
    http::{ClientApiError, HttpClient},
    url::URI_COMPONENT,
};

#[derive(Clone, Debug)]
pub(in crate::views::files) enum FileContent {
    Text(String),
    Binary,
}

pub(in crate::views::files) fn use_read_file(
    path: String,
) -> LocalResource<Result<FileContent, ClientApiError>> {
    let http_client = expect_context::<HttpClient>();
    LocalResource::new(move || {
        let http_client = http_client.clone();
        let path = path.clone();
        async move { read_file(&http_client, &path).await }
    })
}

async fn read_file(http_client: &HttpClient, path: &str) -> Result<FileContent, ClientApiError> {
    let response = http_client.get_response(&read_file_url(path)).await?;
    if !accept_response(&response) {
        return Err(ClientApiError::InvalidResponse);
    }
    if !response.is_success() {
        let message = response.json::<ApiErrorBody>().map_or_else(
            |_| format!("HTTP {}", response.status()),
            |error| error.error,
        );
        return Err(ClientApiError::Server {
            status: response.status(),
            message,
        });
    }
    let content_type = response.header("content-type").unwrap_or_default();
    if !is_text_content(content_type) {
        return Ok(FileContent::Binary);
    }

    Ok(FileContent::Text(response.text_lossy()))
}

pub(in crate::views::files) fn read_file_url(path: &str) -> String {
    format!(
        "/fs/v2/read?path={}",
        utf8_percent_encode(path, URI_COMPONENT)
    )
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
    fn read_file_url_encodes_the_path() {
        assert_eq!(
            read_file_url("/etc/hosts"),
            "/fs/v2/read?path=%2Fetc%2Fhosts"
        );
    }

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
