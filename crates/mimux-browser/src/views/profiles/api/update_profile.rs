use std::rc::Rc;

use leptos::prelude::*;
use leptos_fetch::QueryClient;
use mimux_client::MimuxClient;
use mimux_models::profiles::update::ProfileUpdate;

use super::query::reconcile_profile_after_update;
use crate::shared::grpc::RequestError;

pub(crate) fn use_update_profile(
    on_result: impl Fn(Result<(), RequestError>) + 'static,
) -> Action<ProfileUpdate, ()> {
    let grpc_client = expect_context::<MimuxClient>();
    let query_client = expect_context::<QueryClient>();
    let on_result = Rc::new(on_result);

    Action::new_local(move |update: &ProfileUpdate| {
        let grpc_client = grpc_client.clone();
        let update = update.clone();
        let on_result = Rc::clone(&on_result);
        async move {
            let result = grpc_client
                .update_profile(&update)
                .await
                .map_err(RequestError::from);
            reconcile_profile_after_update(query_client, update.profile_id, &result).await;
            on_result(result);
        }
    })
}
