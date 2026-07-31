use std::time::Duration;

use leptos::prelude::*;
use leptos_fetch::{QueryClient, QueryOptions, QueryScopeLocal};
use percent_encoding::utf8_percent_encode;
use wire::FileListingV2Dto;

use super::check_files_api_compatibility::accept_response;
use crate::shared::{
    http::{ClientApiError, HttpClient},
    url::URI_COMPONENT,
};

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(in crate::pages::files) struct GetFileListing {
    pub(in crate::pages::files) path: Option<String>,
    pub(in crate::pages::files) generation: u64,
}

pub(in crate::pages::files) type FileListingResource =
    LocalResource<(u64, Result<FileListingV2Dto, ClientApiError>)>;

fn get_file_listing_query()
-> QueryScopeLocal<GetFileListing, (u64, Result<FileListingV2Dto, ClientApiError>)> {
    QueryScopeLocal::new(get_file_listing)
        .with_options(QueryOptions::new().with_stale_time(Duration::from_secs(30)))
}

pub(in crate::pages::files) fn use_file_listing(
    request: impl Fn() -> GetFileListing + 'static,
) -> FileListingResource {
    expect_context::<QueryClient>().local_resource(get_file_listing_query(), request)
}

pub(in crate::pages::files) fn lookup_file_listing(
    path: String,
) -> impl Future<Output = Result<FileListingV2Dto, ClientApiError>> {
    let http_client = expect_context::<HttpClient>();
    async move { fetch_file_listing(&http_client, Some(&path)).await }
}

async fn get_file_listing(
    request: GetFileListing,
) -> (u64, Result<FileListingV2Dto, ClientApiError>) {
    let generation = request.generation;
    let http_client = expect_context::<HttpClient>();
    let result = fetch_file_listing(&http_client, request.path.as_deref()).await;
    (generation, result)
}

async fn fetch_file_listing(
    http_client: &HttpClient,
    path: Option<&str>,
) -> Result<FileListingV2Dto, ClientApiError> {
    let response = http_client.get_response(&file_listing_path(path)).await?;
    if !accept_response(&response) {
        return Err(ClientApiError::InvalidResponse);
    }
    response.require_success()?;
    response.json()
}

fn file_listing_path(path: Option<&str>) -> String {
    match path {
        Some(path) => format!(
            "/fs/v2/list?path={}",
            utf8_percent_encode(path, URI_COMPONENT)
        ),
        None => "/fs/v2/list".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_listing_path_encodes_the_path_and_omits_it_for_home() {
        assert_eq!(file_listing_path(None), "/fs/v2/list");
        assert_eq!(
            file_listing_path(Some("/home/u/my dir")),
            "/fs/v2/list?path=%2Fhome%2Fu%2Fmy%20dir"
        );
    }
}
