//! Serves embedded client assets with optional zstd content encoding.

use axum::{
    http::{HeaderMap, StatusCode, Uri, header},
    response::{IntoResponse, Response},
};
use rust_embed::RustEmbed;

mod encoding;

#[derive(RustEmbed)]
#[folder = "../../frontend/client/dist"]
#[compression = "zstd"]
pub(crate) struct Asset;

pub(crate) async fn static_handler(headers: HeaderMap, uri: Uri) -> Response {
    let raw = uri.path().trim_start_matches('/');
    let path = if raw.is_empty() { "index.html" } else { raw };
    let Some(file) = Asset::get(path) else {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    };
    let mime = mime_guess::from_path(path).first_or_octet_stream();
    let accepts_zstd = headers
        .get(header::ACCEPT_ENCODING)
        .is_some_and(|value| encoding::accepts(value, "zstd"));

    if accepts_zstd && let Some(compressed) = Asset::compressed(path) {
        return (
            [
                (header::CONTENT_TYPE, mime.as_ref()),
                (header::CONTENT_ENCODING, compressed.content_encoding()),
                (header::VARY, "Accept-Encoding"),
            ],
            compressed.data.compressed().to_vec(),
        )
            .into_response();
    }

    (
        [
            (header::CONTENT_TYPE, mime.as_ref()),
            (header::VARY, "Accept-Encoding"),
        ],
        file.data.into_owned(),
    )
        .into_response()
}

#[cfg(all(test, not(debug_assertions)))]
mod tests {
    use super::*;

    #[test]
    fn compressed_index_decodes_to_smaller_identical_content() {
        let original = Asset::get("index.html").expect("embedded index");
        let compressed = Asset::compressed("index.html").expect("compressed index");
        assert_eq!(compressed.data.decoded(), original.data.as_ref());
        assert!(compressed.data.compressed().len() < original.data.len());
        eprintln!(
            "index.html original={} compressed={}",
            original.data.len(),
            compressed.data.compressed().len()
        );
    }
}
