//! Client-side fetches for the Files tab. Listing failures degrade to `None`
//! (the browser shows a retry-able empty state); file reads surface the
//! server's structured `FsError` so the viewer can display the reason.

use percent_encoding::utf8_percent_encode;
use wire::{FsError, FsListing};

use crate::transport::COMPONENT;

/// `/fs/list` URL for a directory (`None` = the server's home directory).
pub fn list_url(path: Option<&str>) -> String {
    match path {
        Some(p) => format!("/fs/list?path={}", utf8_percent_encode(p, COMPONENT)),
        None => "/fs/list".to_string(),
    }
}

/// `/fs/read` URL for a file — also usable directly as an `<img src>`.
pub fn read_url(path: &str) -> String {
    format!("/fs/read?path={}", utf8_percent_encode(path, COMPONENT))
}

pub async fn fetch_listing(path: Option<String>) -> Option<FsListing> {
    gloo_net::http::Request::get(&list_url(path.as_deref()))
        .send()
        .await
        .ok()?
        .json::<FsListing>()
        .await
        .ok()
}

/// What the viewer renders for a fetched file.
#[derive(Clone, PartialEq, Eq)]
pub enum FileContent {
    Text(String),
    Binary,
    Error(String),
}

/// True when a Content-Type denotes text renderable in the `<pre>` viewer.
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

pub async fn fetch_file(path: &str) -> FileContent {
    let Ok(resp) = gloo_net::http::Request::get(&read_url(path)).send().await else {
        return FileContent::Error("network error".to_string());
    };
    if !resp.ok() {
        let msg = match resp.json::<FsError>().await {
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
        assert_eq!(list_url(None), "/fs/list");
        assert_eq!(
            list_url(Some("/home/u/my dir")),
            "/fs/list?path=%2Fhome%2Fu%2Fmy%20dir"
        );
    }

    #[test]
    fn read_url_encodes_the_path() {
        assert_eq!(read_url("/etc/hosts"), "/fs/read?path=%2Fetc%2Fhosts");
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
