use std::rc::Rc;

use thiserror::Error;
use wasm_bindgen::JsCast as _;
use wasm_bindgen_futures::JsFuture;

use super::catalog::FileIconCatalog;

#[derive(Clone, Debug, Error)]
pub(super) enum FileIconCatalogLoadError {
    #[error("the browser window is unavailable")]
    MissingWindow,
    #[error("requesting the file icon catalog failed: {0}")]
    Request(String),
    #[error("the file icon catalog response has an unexpected type")]
    InvalidResponse,
    #[error("the file icon catalog request returned HTTP {0}")]
    HttpStatus(u16),
    #[error("reading the file icon catalog response failed: {0}")]
    ResponseBody(String),
    #[error("the file icon catalog response body is not text")]
    InvalidResponseBody,
    #[error("validating the file icon catalog failed: {0}")]
    InvalidCatalog(String),
}

pub(super) async fn load_file_icon_catalog(
    url: &str,
    expected_catalog_id: &str,
) -> Result<Rc<FileIconCatalog>, Rc<FileIconCatalogLoadError>> {
    let window =
        web_sys::window().ok_or_else(|| Rc::new(FileIconCatalogLoadError::MissingWindow))?;
    let response = JsFuture::from(window.fetch_with_str(url))
        .await
        .map_err(|error| Rc::new(FileIconCatalogLoadError::Request(format!("{error:?}"))))?
        .dyn_into::<web_sys::Response>()
        .map_err(|_| Rc::new(FileIconCatalogLoadError::InvalidResponse))?;
    if !response.ok() {
        return Err(Rc::new(FileIconCatalogLoadError::HttpStatus(
            response.status(),
        )));
    }
    let body =
        JsFuture::from(response.text().map_err(|error| {
            Rc::new(FileIconCatalogLoadError::ResponseBody(format!("{error:?}")))
        })?)
        .await
        .map_err(|error| Rc::new(FileIconCatalogLoadError::ResponseBody(format!("{error:?}"))))?
        .as_string()
        .ok_or_else(|| Rc::new(FileIconCatalogLoadError::InvalidResponseBody))?;
    FileIconCatalog::parse(expected_catalog_id, &body)
        .map(Rc::new)
        .map_err(|error| Rc::new(FileIconCatalogLoadError::InvalidCatalog(error.to_string())))
}
