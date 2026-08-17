use std::time::Duration;

use leptos::prelude::*;
use leptos_fetch::{QueryClient, QueryOptions, QueryScopeLocal};
use mimux_wire::{FileListingDto, ListFilesApiError};
use percent_encoding::utf8_percent_encode;

use crate::shared::{
    http::{client_api_error::EndpointApiError, http_client::HttpClient},
    url::URI_COMPONENT,
};

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(in crate::views::files) struct GetFileListing {
    pub(in crate::views::files) path: Option<String>,
    pub(in crate::views::files) generation: u64,
}

pub(in crate::views::files) type FileListingResource =
    LocalResource<(u64, Result<FileListingDto, ListFilesRequestError>)>;
pub(in crate::views::files) type ListFilesRequestError = EndpointApiError<ListFilesApiError>;

fn list_directory_query()
-> QueryScopeLocal<GetFileListing, (u64, Result<FileListingDto, ListFilesRequestError>)> {
    QueryScopeLocal::new(list_directory_with_generation)
        .with_options(QueryOptions::new().with_stale_time(Duration::from_secs(30)))
}

pub(in crate::views::files) fn use_list_directory(
    request: impl Fn() -> GetFileListing + 'static,
) -> FileListingResource {
    expect_context::<QueryClient>().local_resource(list_directory_query(), request)
}

pub(in crate::views::files) fn list_directory(
    path: String,
) -> impl Future<Output = Result<FileListingDto, ListFilesRequestError>> {
    let http_client = expect_context::<HttpClient>();
    async move { list_directory_with_client(&http_client, Some(&path)).await }
}

async fn list_directory_with_generation(
    request: GetFileListing,
) -> (u64, Result<FileListingDto, ListFilesRequestError>) {
    let generation = request.generation;
    let http_client = expect_context::<HttpClient>();
    let result = list_directory_with_client(&http_client, request.path.as_deref()).await;
    (generation, result)
}

async fn list_directory_with_client(
    http_client: &HttpClient,
    path: Option<&str>,
) -> Result<FileListingDto, ListFilesRequestError> {
    http_client
        .get_json_with_api_error(&file_listing_path(path))
        .await
}

fn file_listing_path(path: Option<&str>) -> String {
    match path {
        Some(path) => format!("/fs/list?path={}", utf8_percent_encode(path, URI_COMPONENT)),
        None => "/fs/list".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_listing_path_encodes_the_path_and_omits_it_for_home() {
        assert_eq!(file_listing_path(None), "/fs/list");
        assert_eq!(
            file_listing_path(Some("/home/u/my dir")),
            "/fs/list?path=%2Fhome%2Fu%2Fmy%20dir"
        );
    }
}
