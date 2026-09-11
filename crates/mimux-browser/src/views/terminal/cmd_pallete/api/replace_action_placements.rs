use std::rc::Rc;

use leptos::prelude::*;
use leptos_fetch::QueryClient;
use mimux_client::{MimuxClient, request};
use mimux_models::{CmdPaletteActionId, CmdPaletteActionPlacement};
use mimux_wire::pb::ReplaceCommandPaletteActionPlacementsRequest;

use super::query::{action_placements_query, profile_command_palette_query, profile_keybar_query};
use crate::shared::grpc::RequestError;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ReplaceCommandPaletteActionPlacements {
    pub(crate) action_id: CmdPaletteActionId,
    pub(crate) placements: Vec<CmdPaletteActionPlacement>,
}

impl ReplaceCommandPaletteActionPlacements {
    fn request(&self) -> ReplaceCommandPaletteActionPlacementsRequest {
        ReplaceCommandPaletteActionPlacementsRequest {
            command_palette_action_id: *self.action_id.as_ref(),
            placements: self.placements.iter().map(Into::into).collect(),
        }
    }
}

pub(crate) fn use_replace_command_palette_action_placements(
    on_result: impl Fn(Result<(), RequestError>) + 'static,
) -> Action<ReplaceCommandPaletteActionPlacements, ()> {
    let grpc_client = expect_context::<MimuxClient>();
    let query_client = expect_context::<QueryClient>();
    let on_result = Rc::new(on_result);

    Action::new_local(move |command: &ReplaceCommandPaletteActionPlacements| {
        let grpc_client = grpc_client.clone();
        let query_client = query_client;
        let command = command.clone();
        let on_result = Rc::clone(&on_result);
        async move {
            let result = replace_action_placements(&grpc_client, &command).await;
            reconcile_after_replace(query_client, &command, &result).await;
            on_result(result);
        }
    })
}

async fn replace_action_placements(
    grpc_client: &MimuxClient,
    command: &ReplaceCommandPaletteActionPlacements,
) -> Result<(), RequestError> {
    grpc_client
        .command_palette()
        .replace_command_palette_action_placements(request(command.request()))
        .await?;
    Ok(())
}

async fn reconcile_after_replace(
    query_client: QueryClient,
    command: &ReplaceCommandPaletteActionPlacements,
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
    for placement in &command.placements {
        query_client.invalidate_query(profile_command_palette_query(), placement.profile_id());
        query_client.invalidate_query(profile_keybar_query(), placement.profile_id());
    }
    let _ = query_client
        .fetch_query_local(action_placements_query(), &command.action_id)
        .await;
}

#[cfg(test)]
mod tests {
    use mimux_models::{CmdPaletteMenuId, ProfileId};

    use super::*;

    #[test]
    fn request_carries_the_complete_multi_profile_placement_draft() {
        let command = ReplaceCommandPaletteActionPlacements {
            action_id: CmdPaletteActionId::try_new(9).unwrap(),
            placements: vec![
                CmdPaletteActionPlacement::try_new(
                    ProfileId::try_new(2).unwrap(),
                    vec![CmdPaletteMenuId::try_new(7).unwrap()],
                    true,
                )
                .unwrap(),
                CmdPaletteActionPlacement::try_new(
                    ProfileId::try_new(3).unwrap(),
                    Vec::new(),
                    false,
                )
                .unwrap(),
            ],
        };

        let request = command.request();

        assert_eq!(request.command_palette_action_id, 9);
        assert_eq!(request.placements.len(), 2);
        assert_eq!(request.placements[0].command_palette_menu_ids, [7]);
        assert!(request.placements[0].keybar);
        assert!(request.placements[1].command_palette_menu_ids.is_empty());
        assert!(!request.placements[1].keybar);
    }
}
