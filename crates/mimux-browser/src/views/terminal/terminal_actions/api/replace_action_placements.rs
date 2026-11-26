use std::rc::Rc;

use leptos::prelude::*;
use leptos_fetch::QueryClient;
use mimux_client::{MimuxClient, request};
use mimux_models::{TerminalActionId, TerminalActionPlacement};
use mimux_wire::pb::ReplaceTerminalActionPlacementsRequest;

use super::query::{
    action_placements_query, command_palette_menu_graph_query, terminal_keybar_query,
};
use crate::shared::grpc::RequestError;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ReplaceTerminalActionPlacements {
    pub(crate) action_id: TerminalActionId,
    pub(crate) placement: TerminalActionPlacement,
}

impl ReplaceTerminalActionPlacements {
    fn request(&self) -> ReplaceTerminalActionPlacementsRequest {
        ReplaceTerminalActionPlacementsRequest {
            terminal_action_id: *self.action_id.as_ref(),
            placement: Some((&self.placement).into()),
        }
    }
}

/// Calls `on_result` with the dispatched command, since the view that dispatched it can be disposed
/// before the result arrives, as when the placements reload a save triggers replaces it.
pub(crate) fn use_replace_terminal_action_placements(
    on_result: impl Fn(&ReplaceTerminalActionPlacements, Result<(), RequestError>) + 'static,
) -> Action<ReplaceTerminalActionPlacements, ()> {
    let grpc_client = expect_context::<MimuxClient>();
    let query_client = expect_context::<QueryClient>();
    let on_result = Rc::new(on_result);

    Action::new_local(move |command: &ReplaceTerminalActionPlacements| {
        let grpc_client = grpc_client.clone();
        let query_client = query_client;
        let command = command.clone();
        let on_result = Rc::clone(&on_result);
        async move {
            let result = replace_action_placements(&grpc_client, &command).await;
            reconcile_after_replace(query_client, &command, &result).await;
            on_result(&command, result);
        }
    })
}

async fn replace_action_placements(
    grpc_client: &MimuxClient,
    command: &ReplaceTerminalActionPlacements,
) -> Result<(), RequestError> {
    grpc_client
        .terminal_actions()
        .replace_terminal_action_placements(request(command.request()))
        .await?;
    Ok(())
}

async fn reconcile_after_replace(
    query_client: QueryClient,
    command: &ReplaceTerminalActionPlacements,
    result: &Result<(), RequestError>,
) {
    let should_refetch = result.is_ok()
        || result
            .as_ref()
            .is_err_and(RequestError::requires_reconciliation);
    if !should_refetch {
        return;
    }

    query_client.invalidate_query(action_placements_query(), command.action_id);
    query_client.invalidate_query_scope(command_palette_menu_graph_query());
    query_client.invalidate_query_scope(terminal_keybar_query());
    let _ = query_client
        .fetch_query_local(action_placements_query(), &command.action_id)
        .await;
}
