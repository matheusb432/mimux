use std::rc::Rc;

use leptos::prelude::*;
use leptos_fetch::QueryClient;
use mimux_client::{MimuxClient, request};
use mimux_models::{ProfileFileFilter, ProfileId};
use mimux_wire::pb::{self, SetProfileFileFilterRequest};

use super::query::reconcile_profile_queries_after_mutation;
use crate::shared::grpc::RequestError;

#[derive(Clone)]
pub(crate) struct SetProfileFileFilter {
    pub profile_id: ProfileId,
    pub file_filter: ProfileFileFilter,
}

async fn set_profile_file_filter(
    grpc_client: &MimuxClient,
    input: &SetProfileFileFilter,
) -> Result<(), RequestError> {
    let file_filter = match input.file_filter {
        ProfileFileFilter::ProfileProjects => pb::ProfileFileFilter::ProfileProjects,
        ProfileFileFilter::AllFiles => pb::ProfileFileFilter::AllFiles,
    };
    grpc_client
        .profiles()
        .set_profile_file_filter(request(SetProfileFileFilterRequest {
            profile_id: *input.profile_id.as_ref(),
            file_filter: file_filter.into(),
        }))
        .await?;
    Ok(())
}

pub(crate) fn use_set_profile_file_filter(
    on_result: impl Fn(Result<(), RequestError>) + 'static,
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
            let result = set_profile_file_filter(&grpc_client, &input).await;
            on_result(result.clone());
            reconcile_profile_queries_after_mutation(query_client, &result).await;
        }
    })
}
