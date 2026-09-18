use std::rc::Rc;

use leptos::prelude::*;
use leptos_fetch::QueryClient;
use mimux_client::{MimuxClient, request};
use mimux_models::{
    TerminalKeybarConfiguration,
    terminal_keybar::{TerminalKeybarId, TerminalKeybarTitle},
};
use mimux_wire::pb::ReplaceTerminalKeybarRequest;

use super::query::terminal_keybar_query;
use crate::shared::grpc::RequestError;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ReplaceTerminalKeybar {
    pub(crate) terminal_keybar_id: TerminalKeybarId,
    pub(crate) title: Option<TerminalKeybarTitle>,
    pub(crate) configuration: TerminalKeybarConfiguration,
}

pub(crate) fn use_replace_terminal_keybar(
    on_result: impl Fn(Result<(), RequestError>) + 'static,
) -> Action<ReplaceTerminalKeybar, ()> {
    let grpc_client = expect_context::<MimuxClient>();
    let query_client = expect_context::<QueryClient>();
    let on_result = Rc::new(on_result);

    Action::new_local(move |command: &ReplaceTerminalKeybar| {
        let grpc_client = grpc_client.clone();
        let query_client = query_client;
        let command = command.clone();
        let on_result = Rc::clone(&on_result);
        async move {
            let result = replace_terminal_keybar(&grpc_client, &command).await;
            reconcile_terminal_keybar_after_replace(query_client, &command, &result).await;
            on_result(result);
        }
    })
}

async fn replace_terminal_keybar(
    grpc_client: &MimuxClient,
    command: &ReplaceTerminalKeybar,
) -> Result<(), RequestError> {
    grpc_client
        .terminal_actions()
        .replace_terminal_keybar(request(ReplaceTerminalKeybarRequest {
            terminal_keybar_id: *command.terminal_keybar_id.as_ref(),
            title: command.title.as_ref().map(ToString::to_string),
            actions: command
                .configuration
                .placements()
                .iter()
                .map(|id| *id.as_ref())
                .collect(),
        }))
        .await?;
    Ok(())
}

async fn reconcile_terminal_keybar_after_replace(
    query_client: QueryClient,
    command: &ReplaceTerminalKeybar,
    result: &Result<(), RequestError>,
) {
    let should_refetch = result.is_ok()
        || result
            .as_ref()
            .is_err_and(RequestError::requires_reconciliation);
    if should_refetch {
        crate::views::terminal::terminal_layouts::api::invalidate_terminal_setups();
        query_client.invalidate_query(terminal_keybar_query(), command.terminal_keybar_id);
        let _ = query_client
            .fetch_query_local(terminal_keybar_query(), &command.terminal_keybar_id)
            .await;
    }
}
