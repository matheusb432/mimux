use std::rc::Rc;

use leptos::prelude::*;
use leptos_fetch::QueryClient;
use mimux_client::{MimuxClient, request};
use mimux_models::ProfileId;
use mimux_wire::pb::SetActiveProfileRequest;

use super::query::reconcile_profile_queries_after_mutation;
use crate::shared::grpc::RequestError;

async fn set_active_profile(
    grpc_client: &MimuxClient,
    profile_id: ProfileId,
) -> Result<(), RequestError> {
    grpc_client
        .profiles()
        .set_active_profile(request(SetActiveProfileRequest {
            profile_id: *profile_id.as_ref(),
        }))
        .await?;
    Ok(())
}

pub(crate) fn use_set_active_profile(
    on_result: impl Fn(Result<(), RequestError>) + 'static,
) -> Action<ProfileId, ()> {
    let grpc_client = expect_context::<MimuxClient>();
    let query_client = expect_context::<QueryClient>();
    let on_result = Rc::new(on_result);

    Action::new_local(move |profile_id: &ProfileId| {
        let grpc_client = grpc_client.clone();
        let query_client = query_client;
        let profile_id = *profile_id;
        let on_result = Rc::clone(&on_result);
        async move {
            let result = set_active_profile(&grpc_client, profile_id).await;
            reconcile_profile_queries_after_mutation(query_client, &result).await;
            on_result(result);
        }
    })
}
