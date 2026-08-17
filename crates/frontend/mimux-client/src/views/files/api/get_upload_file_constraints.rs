use std::{collections::BTreeSet, time::Duration};

use leptos::prelude::*;
use leptos_fetch::{QueryClient, QueryOptions, QueryScopeLocal};
use mimux_wire::UploadFileConstraintsDto;

use crate::shared::http::{client_api_error::ClientApiError, http_client::HttpClient};

const UPLOAD_FILE_CONSTRAINTS_PATH: &str = "/fs/upload-constraints";

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::views::files) struct UploadFileConstraints {
    extensions_allowed: Vec<String>,
    size_bytes_max: u64,
}

impl UploadFileConstraints {
    pub(in crate::views::files) fn accept(&self) -> String {
        self.extensions_allowed
            .iter()
            .map(|extension| format!(".{extension}"))
            .collect::<Vec<_>>()
            .join(",")
    }

    pub(in crate::views::files) fn allows_extension(&self, extension: &str) -> bool {
        self.extensions_allowed
            .iter()
            .any(|allowed| extension.eq_ignore_ascii_case(allowed))
    }

    pub(in crate::views::files) const fn size_bytes_max(&self) -> u64 {
        self.size_bytes_max
    }
}

impl TryFrom<UploadFileConstraintsDto> for UploadFileConstraints {
    type Error = ClientApiError;

    fn try_from(value: UploadFileConstraintsDto) -> Result<Self, Self::Error> {
        let mut unique = BTreeSet::new();
        let extensions_are_valid = !value.extensions_allowed.is_empty()
            && value.extensions_allowed.iter().all(|extension| {
                !extension.is_empty()
                    && extension.chars().all(|character| {
                        character.is_ascii_lowercase() || character.is_ascii_digit()
                    })
                    && unique.insert(extension.as_str())
            });
        if !extensions_are_valid || value.size_bytes_max == 0 {
            return Err(ClientApiError::InvalidResponse);
        }

        Ok(Self {
            extensions_allowed: value.extensions_allowed,
            size_bytes_max: value.size_bytes_max,
        })
    }
}

pub(in crate::views::files) type UploadFileConstraintsResource =
    LocalResource<Result<UploadFileConstraints, ClientApiError>>;

fn upload_file_constraints_query()
-> QueryScopeLocal<(), Result<UploadFileConstraints, ClientApiError>> {
    QueryScopeLocal::new(fetch_upload_file_constraints).with_options(
        QueryOptions::new()
            .with_stale_time(Duration::MAX)
            .with_gc_time(Duration::MAX),
    )
}

pub(in crate::views::files) fn use_upload_file_constraints() -> UploadFileConstraintsResource {
    expect_context::<QueryClient>().local_resource(upload_file_constraints_query(), || ())
}

pub(in crate::views::files) async fn retry_upload_file_constraints(
    query_client: QueryClient,
    http_client: HttpClient,
) -> Result<UploadFileConstraints, ClientApiError> {
    let result = fetch_upload_file_constraints_with_client(&http_client).await;
    query_client.set_query_local(upload_file_constraints_query(), (), result.clone());
    result
}

async fn fetch_upload_file_constraints() -> Result<UploadFileConstraints, ClientApiError> {
    let http_client = expect_context::<HttpClient>();
    fetch_upload_file_constraints_with_client(&http_client).await
}

async fn fetch_upload_file_constraints_with_client(
    http_client: &HttpClient,
) -> Result<UploadFileConstraints, ClientApiError> {
    let response = http_client
        .get_response(UPLOAD_FILE_CONSTRAINTS_PATH)
        .await?;
    if !response.is_success() {
        return Err(ClientApiError::InvalidResponse);
    }

    response.json::<UploadFileConstraintsDto>()?.try_into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constraints_build_a_native_accept_filter() {
        let constraints = UploadFileConstraints::try_from(UploadFileConstraintsDto {
            extensions_allowed: vec!["txt".into(), "md".into()],
            size_bytes_max: 2048,
        })
        .unwrap();

        assert_eq!(constraints.accept(), ".txt,.md");
        assert!(constraints.allows_extension("MD"));
        assert_eq!(constraints.size_bytes_max(), 2048);
    }

    #[test]
    fn constraints_reject_malformed_server_values() {
        for extensions_allowed in [
            Vec::new(),
            vec![".txt".into()],
            vec!["TXT".into()],
            vec!["txt".into(), "txt".into()],
        ] {
            assert_eq!(
                UploadFileConstraints::try_from(UploadFileConstraintsDto {
                    extensions_allowed,
                    size_bytes_max: 2048,
                }),
                Err(ClientApiError::InvalidResponse),
            );
        }
    }
}
