use std::{collections::BTreeSet, time::Duration};

use leptos::prelude::*;
use leptos_fetch::{QueryClient, QueryOptions, QueryScopeLocal};
use mimux_client::{MimuxClient, request};
use mimux_wire::v1::{GetUploadFileConstraintsRequest, GetUploadFileConstraintsResponse};

use crate::shared::grpc::{ClientApiError, EndpointApiError, endpoint_error};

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

impl TryFrom<GetUploadFileConstraintsResponse> for UploadFileConstraints {
    type Error = ClientApiError;

    fn try_from(value: GetUploadFileConstraintsResponse) -> Result<Self, Self::Error> {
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
    LocalResource<Result<UploadFileConstraints, EndpointApiError>>;

fn upload_file_constraints_query()
-> QueryScopeLocal<(), Result<UploadFileConstraints, EndpointApiError>> {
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
    grpc_client: MimuxClient,
) -> Result<UploadFileConstraints, EndpointApiError> {
    let result = fetch_upload_file_constraints_with_client(&grpc_client).await;
    query_client.set_query_local(upload_file_constraints_query(), (), result.clone());
    result
}

async fn fetch_upload_file_constraints() -> Result<UploadFileConstraints, EndpointApiError> {
    let grpc_client = expect_context::<MimuxClient>();
    fetch_upload_file_constraints_with_client(&grpc_client).await
}

async fn fetch_upload_file_constraints_with_client(
    grpc_client: &MimuxClient,
) -> Result<UploadFileConstraints, EndpointApiError> {
    grpc_client
        .files()
        .get_upload_file_constraints(request(GetUploadFileConstraintsRequest {}))
        .await
        .map_err(endpoint_error)?
        .into_inner()
        .try_into()
        .map_err(EndpointApiError::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constraints_build_a_native_accept_filter() {
        let constraints = UploadFileConstraints::try_from(GetUploadFileConstraintsResponse {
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
                UploadFileConstraints::try_from(GetUploadFileConstraintsResponse {
                    extensions_allowed,
                    size_bytes_max: 2048,
                }),
                Err(ClientApiError::InvalidResponse),
            );
        }
    }
}
