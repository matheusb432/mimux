use std::time::Duration;

use futures_channel::oneshot;
use futures_util::{FutureExt as _, future::Shared};
use leptos::prelude::*;
use leptos_fetch::{QueryClient, QueryOptions, QueryScopeLocal};
use mimux_client::{MimuxClient, request};
use mimux_wire::pb::{GetUploadFileConstraintsRequest, GetUploadFileConstraintsResponse};

use crate::shared::grpc::RequestError;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct UploadFileConstraints {
    size_bytes_max: u64,
}

impl UploadFileConstraints {
    pub(crate) const fn size_bytes_max(&self) -> u64 {
        self.size_bytes_max
    }
}

impl TryFrom<GetUploadFileConstraintsResponse> for UploadFileConstraints {
    type Error = RequestError;

    fn try_from(value: GetUploadFileConstraintsResponse) -> Result<Self, Self::Error> {
        if value.size_bytes_max == 0 {
            return Err(RequestError::InvalidResponse);
        }

        Ok(Self {
            size_bytes_max: value.size_bytes_max,
        })
    }
}

pub(crate) type UploadFileConstraintsResource =
    LocalResource<Result<UploadFileConstraints, RequestError>>;

fn upload_file_constraints_query()
-> QueryScopeLocal<(), Result<UploadFileConstraints, RequestError>> {
    QueryScopeLocal::new(fetch_upload_file_constraints).with_options(
        QueryOptions::new()
            .with_stale_time(Duration::MAX)
            .with_gc_time(Duration::MAX),
    )
}

pub(crate) fn use_upload_file_constraints() -> UploadFileConstraintsResource {
    expect_context::<QueryClient>().local_resource(upload_file_constraints_query(), || ())
}

pub(crate) async fn retry_upload_file_constraints(
    query_client: QueryClient,
    grpc_client: MimuxClient,
) -> Result<UploadFileConstraints, RequestError> {
    let result = fetch_upload_file_constraints_with_client(&grpc_client).await;
    query_client.set_query_local(upload_file_constraints_query(), (), result.clone());
    result
}

/// The upload limit the computer reported with the app's first authentication check, which spares
/// the constraints a request of their own; `None` from a computer that predates the report or a
/// failed check.
#[derive(Clone)]
struct ReportedUploadLimit(Shared<oneshot::Receiver<Option<u64>>>);

/// Reports the limit to the constraints once.
#[derive(Clone, Copy)]
pub(crate) struct UploadLimitReport(StoredValue<Option<oneshot::Sender<Option<u64>>>>);

impl UploadLimitReport {
    pub(crate) fn report(self, size_bytes_max: Option<u64>) {
        if let Some(sender) = self.0.try_update_value(Option::take).flatten() {
            let _ = sender.send(size_bytes_max);
        }
    }
}

/// Lets the authentication gate's first check answer the upload constraints.
pub(crate) fn provide_reported_upload_limit() -> UploadLimitReport {
    let (sender, receiver) = oneshot::channel();
    provide_context(ReportedUploadLimit(receiver.shared()));
    UploadLimitReport(StoredValue::new(Some(sender)))
}

async fn fetch_upload_file_constraints() -> Result<UploadFileConstraints, RequestError> {
    let grpc_client = expect_context::<MimuxClient>();
    let reported = use_context::<ReportedUploadLimit>();
    if let Some(ReportedUploadLimit(reported)) = reported
        && let Ok(Some(size_bytes_max)) = reported.await
    {
        return UploadFileConstraints::try_from(GetUploadFileConstraintsResponse {
            size_bytes_max,
        });
    }
    fetch_upload_file_constraints_with_client(&grpc_client).await
}

async fn fetch_upload_file_constraints_with_client(
    grpc_client: &MimuxClient,
) -> Result<UploadFileConstraints, RequestError> {
    grpc_client
        .files()
        .get_upload_file_constraints(request(GetUploadFileConstraintsRequest {}))
        .await?
        .into_inner()
        .try_into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constraints_accept_a_positive_upload_size_limit() {
        let constraints = UploadFileConstraints::try_from(GetUploadFileConstraintsResponse {
            size_bytes_max: 2048,
        })
        .unwrap();

        assert_eq!(constraints.size_bytes_max(), 2048);
    }

    #[test]
    fn constraints_reject_a_zero_upload_size_limit() {
        assert_eq!(
            UploadFileConstraints::try_from(GetUploadFileConstraintsResponse { size_bytes_max: 0 }),
            Err(RequestError::InvalidResponse),
        );
    }
}
