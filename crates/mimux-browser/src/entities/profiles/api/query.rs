use std::time::Duration;

use leptos::prelude::*;
use leptos_fetch::{QueryClient, QueryOptions, QueryScopeLocal};
use mimux_client::{MimuxClient, request};
use mimux_models::Profiles;
use mimux_wire::v1::ListProfilesRequest;

use crate::shared::grpc::{EndpointApiError, RequestError, endpoint_error, invalid_response};

pub(crate) type GetProfilesRequestError = EndpointApiError;

fn get_profiles_query() -> QueryScopeLocal<(), Result<Profiles, GetProfilesRequestError>> {
    QueryScopeLocal::new(|| async {
        let response = expect_context::<MimuxClient>()
            .profiles()
            .list_profiles(request(ListProfilesRequest {}))
            .await
            .map_err(endpoint_error)?;

        response
            .into_inner()
            .try_into()
            .map_err(|_| invalid_response())
    })
    .with_options(profile_query_options())
}

pub(crate) fn use_get_profiles() -> LocalResource<Result<Profiles, GetProfilesRequestError>> {
    expect_context::<QueryClient>().local_resource(get_profiles_query(), || ())
}

pub(crate) fn invalidate_profile_queries() {
    let query_client = expect_context::<QueryClient>();
    query_client.invalidate_query_scope(get_profiles_query());
}

pub(crate) async fn reconcile_profile_queries_after_mutation<Error>(
    query_client: QueryClient,
    result: &Result<(), Error>,
) where
    Error: RequestError,
{
    let requires_reconciliation = match result {
        Ok(()) => true,
        Err(error) => error.requires_reconciliation(),
    };
    if !requires_reconciliation {
        return;
    }

    query_client.invalidate_query_scope(get_profiles_query());
    let _ = query_client
        .fetch_query_local(get_profiles_query(), ())
        .await;
}

fn profile_query_options() -> QueryOptions {
    QueryOptions::new()
        .with_stale_time(Duration::from_secs(30))
        .with_gc_time(Duration::from_mins(5))
}
