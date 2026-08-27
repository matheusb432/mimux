use std::rc::Rc;

use leptos::prelude::*;
use leptos_fetch::QueryClient;
use mimux_client::{MimuxClient, request};
use mimux_models::{ProfileFileFilter, ProfileName};
use mimux_wire::v1::{self, SetProfileFileFilterRequest};

use super::query::reconcile_profile_queries_after_mutation;
use crate::shared::grpc::{EndpointApiError, endpoint_error};

pub(crate) type SetProfileFileFilterRequestError = EndpointApiError;

#[derive(Clone)]
pub(crate) struct SetProfileFileFilter {
    pub profile_name: ProfileName,
    pub file_filter: ProfileFileFilter,
}

pub(crate) fn use_set_profile_file_filter(
    on_result: impl Fn(Result<(), SetProfileFileFilterRequestError>) + 'static,
) -> Action<SetProfileFileFilter, ()> {
    let grpc_client = expect_context::<MimuxClient>();
    let query_client = expect_context::<QueryClient>();
    let on_result = Rc::new(on_result);

    Action::new_local(move |input: &SetProfileFileFilter| {
        let grpc_client = grpc_client.clone();
        let query_client = query_client;
        let input = input.clone();
        let on_result = Rc::clone(&on_result);
        async move {
            let file_filter = match input.file_filter {
                ProfileFileFilter::ProfileProjects => v1::ProfileFileFilter::ProfileProjects,
                ProfileFileFilter::AllFiles => v1::ProfileFileFilter::AllFiles,
            };
            let result = grpc_client
                .profiles()
                .set_profile_file_filter(request(SetProfileFileFilterRequest {
                    profile_name: input.profile_name.as_str().to_owned(),
                    file_filter: file_filter.into(),
                }))
                .await
                .map(|_| ())
                .map_err(endpoint_error);
            on_result(result.clone());
            reconcile_profile_queries_after_mutation(query_client, &result).await;
        }
    })
}
