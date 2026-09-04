//! Serves embedded client assets with optional zstd content encoding.

use std::path::Path;

use axum::{
    http::{HeaderMap, HeaderValue, StatusCode, Uri, header},
    response::{IntoResponse, Response},
};
use rust_embed::RustEmbed;

mod encoding;

#[derive(RustEmbed)]
#[folder = "browser-dist"]
#[compression = "zstd"]
pub(crate) struct Asset;

pub(crate) async fn static_handler(headers: HeaderMap, uri: Uri) -> Response {
    let raw = uri.path().trim_start_matches('/');
    let requested_path = if raw.is_empty() { "index.html" } else { raw };
    let (path, file) = if let Some(file) = Asset::get(requested_path) {
        (requested_path, file)
    } else if is_client_navigation(&headers, requested_path) {
        let Some(index) = Asset::get("index.html") else {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                "client index unavailable",
            )
                .into_response();
        };
        ("index.html", index)
    } else {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    };
    let mime = mime_guess::from_path(path).first_or_octet_stream();
    let accepts_zstd = headers
        .get(header::ACCEPT_ENCODING)
        .is_some_and(|value| encoding::accepts(value, "zstd"));

    let mut response = if accepts_zstd && let Some(compressed) = Asset::compressed(path) {
        (
            [
                (header::CONTENT_TYPE, mime.as_ref()),
                (header::CONTENT_ENCODING, compressed.content_encoding()),
                (header::VARY, "Accept-Encoding"),
            ],
            compressed.data.compressed().to_vec(),
        )
            .into_response()
    } else {
        (
            [
                (header::CONTENT_TYPE, mime.as_ref()),
                (header::VARY, "Accept-Encoding"),
            ],
            file.data.into_owned(),
        )
            .into_response()
    };
    if let Some(cache_control) = asset_cache_control(path) {
        response
            .headers_mut()
            .insert(header::CACHE_CONTROL, cache_control);
    }
    response
}

fn asset_cache_control(path: &str) -> Option<HeaderValue> {
    path.starts_with("file-icons/")
        .then(|| HeaderValue::from_static("public, max-age=31536000, immutable"))
}

fn is_client_navigation(headers: &HeaderMap, path: &str) -> bool {
    Path::new(path).extension().is_none()
        && headers
            .get(header::ACCEPT)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.split(',').any(|item| item.trim() == "text/html"))
}

#[cfg(test)]
mod navigation_tests {
    use super::*;

    #[test]
    fn extensionless_html_requests_use_client_routing() {
        let headers = HeaderMap::from_iter([(header::ACCEPT, "text/html".parse().unwrap())]);

        assert!(is_client_navigation(&headers, "files"));
        assert!(is_client_navigation(&headers, "settings/terminal"));
        assert!(!is_client_navigation(&headers, "missing.js"));
    }

    #[test]
    fn extensionless_non_html_requests_remain_missing_assets() {
        let headers = HeaderMap::from_iter([(header::ACCEPT, "application/json".parse().unwrap())]);

        assert!(!is_client_navigation(&headers, "missing"));
    }

    #[test]
    fn versioned_file_icon_assets_are_immutable() {
        assert_eq!(
            asset_cache_control("file-icons/catppuccin-v1.26.0/catalog.tsv")
                .unwrap()
                .to_str()
                .unwrap(),
            "public, max-age=31536000, immutable"
        );
        assert!(asset_cache_control("index.html").is_none());
    }
}

#[cfg(all(test, not(debug_assertions)))]
mod tests {
    use super::*;

    #[test]
    fn compressed_index_decodes_to_smaller_identical_content() {
        let original = Asset::get("index.html").unwrap();
        let compressed = Asset::compressed("index.html").unwrap();
        assert_eq!(compressed.data.decoded(), original.data.as_ref());
        assert!(compressed.data.compressed().len() < original.data.len());
        eprintln!(
            "index.html original={} compressed={}",
            original.data.len(),
            compressed.data.compressed().len()
        );
    }
}
