use std::rc::Rc;

use leptos::prelude::*;
use leptos_fetch::QueryClient;
use mimux_client::{MimuxClient, request};
use mimux_models::{ProfileId, ProfileKeybarConfiguration};
use mimux_wire::pb::{ReplaceProfileKeybarRequest, TerminalActionTarget};

use super::query::profile_keybar_query;
use crate::shared::grpc::RequestError;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ReplaceProfileKeybar {
    pub(crate) profile_id: ProfileId,
    pub(crate) configuration: ProfileKeybarConfiguration,
}

pub(crate) fn use_replace_profile_keybar(
    on_result: impl Fn(Result<(), RequestError>) + 'static,
) -> Action<ReplaceProfileKeybar, ()> {
    let grpc_client = expect_context::<MimuxClient>();
    let query_client = expect_context::<QueryClient>();
    let on_result = Rc::new(on_result);

    Action::new_local(move |command: &ReplaceProfileKeybar| {
        let grpc_client = grpc_client.clone();
        let query_client = query_client;
        let command = command.clone();
        let on_result = Rc::clone(&on_result);
        async move {
            let result = replace_profile_keybar(&grpc_client, &command).await;
            reconcile_profile_keybar_after_replace(query_client, &command, &result).await;
            on_result(result);
        }
    })
}

async fn replace_profile_keybar(
    grpc_client: &MimuxClient,
    command: &ReplaceProfileKeybar,
) -> Result<(), RequestError> {
    grpc_client
        .command_palette()
        .replace_profile_keybar(request(ReplaceProfileKeybarRequest {
            profile_id: *command.profile_id.as_ref(),
            actions: command
                .configuration
                .placements()
                .iter()
                .map(TerminalActionTarget::from)
                .collect(),
        }))
        .await?;
    Ok(())
}

async fn reconcile_profile_keybar_after_replace(
    query_client: QueryClient,
    command: &ReplaceProfileKeybar,
    result: &Result<(), RequestError>,
) {
    let should_refetch = result.is_ok()
        || result
            .as_ref()
            .is_err_and(RequestError::requires_reconciliation);
    if should_refetch {
        query_client.invalidate_query(profile_keybar_query(), command.profile_id);
        let _ = query_client
            .fetch_query_local(profile_keybar_query(), &command.profile_id)
            .await;
    }
}
