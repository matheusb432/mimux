use serde::Deserialize;

pub(crate) mod blocking;

pub(crate) mod compatibility;
pub(crate) mod list;
pub(crate) mod list_v1;
pub(crate) mod read;

const API_VERSION_HEADER: &str = "x-mimux-files-api-version";
const API_VERSION_V2: &str = "2";

fn with_api_version_v2(mut response: axum::response::Response) -> axum::response::Response {
    response.headers_mut().insert(
        axum::http::HeaderName::from_static(API_VERSION_HEADER),
        axum::http::HeaderValue::from_static(API_VERSION_V2),
    );
    response
}

#[derive(Deserialize)]
pub(crate) struct PathQuery {
    #[serde(default)]
    pub(crate) path: Option<String>,
}
