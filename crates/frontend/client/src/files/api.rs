//! HTTP client for the read-only file browser.
//!
//! Directory failures return `None`; file reads preserve the server's structured error.

use percent_encoding::utf8_percent_encode;
use wire::{FileErrorDto, FileListingV2Dto};

use super::compatibility;
use crate::transport::COMPONENT;

/// Builds a directory-listing URL. `None` selects the server's home directory.
pub fn list_url(path: Option<&str>) -> String {
    match path {
        Some(p) => format!("/fs/v2/list?path={}", utf8_percent_encode(p, COMPONENT)),
        None => "/fs/v2/list".to_string(),
    }
}

/// Builds a file-read URL, which can also be used as an image source.
pub fn read_url(path: &str) -> String {
    format!("/fs/v2/read?path={}", utf8_percent_encode(path, COMPONENT))
}

/// Fetches a directory listing, returning `None` after transport or decoding failure.
pub async fn fetch_listing(path: Option<String>) -> Option<FileListingV2Dto> {
    let response = gloo_net::http::Request::get(&list_url(path.as_deref()))
        .send()
        .await
        .ok()?;
    if !compatibility::accept_response(&response) {
        return None;
    }
    response.json::<FileListingV2Dto>().await.ok()
}

/// File content ready for the viewer.
#[derive(Clone, PartialEq, Eq)]
pub enum FileContent {
    /// UTF-8 text ready to display.
    Text(String),
    /// Content that requires the browser's native binary rendering path.
    Binary,
    /// A transport or server error safe to show in the viewer.
    Error(String),
}

/// Reports whether a content type can be rendered as text.
pub fn is_text_content(ctype: &str) -> bool {
    let essence = ctype.split(';').next().unwrap_or("").trim();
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

/// Fetches a file and classifies its response for the viewer.
pub async fn fetch_file(path: &str) -> FileContent {
    let Ok(resp) = gloo_net::http::Request::get(&read_url(path)).send().await else {
        return FileContent::Error("network error".to_string());
    };
    if !compatibility::accept_response(&resp) {
        return FileContent::Error("reloading application".to_string());
    }
    if !resp.ok() {
        let msg = match resp.json::<FileErrorDto>().await {
            Ok(e) => e.error,
            Err(_) => format!("HTTP {}", resp.status()),
        };
        return FileContent::Error(msg);
    }
    let ctype = resp.headers().get("content-type").unwrap_or_default();
    if !is_text_content(&ctype) {
        return FileContent::Binary;
    }
    match resp.text().await {
        Ok(t) => FileContent::Text(t),
        Err(_) => FileContent::Binary,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_url_encodes_the_path_and_omits_it_for_home() {
        assert_eq!(list_url(None), "/fs/v2/list");
        assert_eq!(
            list_url(Some("/home/u/my dir")),
            "/fs/v2/list?path=%2Fhome%2Fu%2Fmy%20dir"
        );
    }

    #[test]
    fn read_url_encodes_the_path() {
        assert_eq!(read_url("/etc/hosts"), "/fs/v2/read?path=%2Fetc%2Fhosts");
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
