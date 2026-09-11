use std::rc::Rc;

use leptos::prelude::*;
use leptos_fetch::QueryClient;
use mimux_client::{MimuxClient, request};
use mimux_models::{ProfileId, ProfileName};
use mimux_wire::pb::CreateProfileRequest;

use super::query::reconcile_profile_queries_after_mutation;
use crate::shared::grpc::RequestError;

async fn create_profile(
    grpc_client: &MimuxClient,
    profile_name: &ProfileName,
) -> Result<ProfileId, RequestError> {
    let response = grpc_client
        .profiles()
        .create_profile(request(CreateProfileRequest {
            profile_name: profile_name.as_str().to_owned(),
        }))
        .await?
        .into_inner();
    ProfileId::try_new(response.profile_id).map_err(|_| RequestError::InvalidResponse)
}

pub(crate) fn use_create_profile(
    on_result: impl Fn(Result<ProfileId, RequestError>) + 'static,
) -> Action<ProfileName, ()> {
    let grpc_client = expect_context::<MimuxClient>();
    let query_client = expect_context::<QueryClient>();
    let on_result = Rc::new(on_result);

    Action::new_local(move |profile_name: &ProfileName| {
        let grpc_client = grpc_client.clone();
        let query_client = query_client;
        let profile_name = profile_name.clone();
        let on_result = Rc::clone(&on_result);
        async move {
            let result = create_profile(&grpc_client, &profile_name).await;
            reconcile_profile_queries_after_mutation(query_client, &result).await;
            on_result(result);
        }
    })
}
