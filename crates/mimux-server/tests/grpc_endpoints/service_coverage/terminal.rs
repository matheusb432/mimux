//! Covers the terminal action and command palette service, the terminal session service without a
//! multiplexer, and the retired REST API.

use super::*;

#[tokio::test(flavor = "multi_thread")]
#[expect(
    clippy::too_many_lines,
    reason = "one server exercises every terminal action, palette, and session RPC in dependency order"
)]
async fn terminal_service_rpcs_manage_actions_palettes_and_sessions_and_rest_is_retired() {
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let channel = connect(server.port()).await;
    let mut command_palette = TerminalActionServiceClient::new(channel.clone());
    let initial_action_count = command_palette
        .list_terminal_actions(ListTerminalActionsRequest {})
        .await
        .unwrap()
        .into_inner()
        .actions
        .len();
    let action_id = command_palette
        .create_terminal_action(CreateTerminalActionRequest {
            configuration: Some(text_configuration(Some("Insert pwd"), "pwd", true)),
        })
        .await
        .unwrap()
        .into_inner()
        .terminal_action_id;
    let actions = command_palette
        .list_terminal_actions(ListTerminalActionsRequest {})
        .await
        .unwrap()
        .into_inner()
        .actions;
    assert_eq!(actions.len(), initial_action_count + 1);
    let created_action = actions
        .iter()
        .find(|action| action.terminal_action_id == action_id)
        .unwrap();
    assert!(matches!(
        created_action
            .configuration
            .as_ref()
            .unwrap()
            .definition
            .as_ref()
            .unwrap()
            .value
            .as_ref(),
        Some(terminal_action_definition::Value::Text(
            TerminalTextAction { submit: true, .. }
        ))
    ));
    command_palette
        .update_terminal_action(UpdateTerminalActionRequest {
            configuration_observed: None,
            terminal_action_id: action_id,
            configuration: Some(text_configuration(None, "ls", false)),
        })
        .await
        .unwrap();
    let updated_action = command_palette
        .list_terminal_actions(ListTerminalActionsRequest {})
        .await
        .unwrap()
        .into_inner()
        .actions
        .into_iter()
        .find(|action| action.terminal_action_id == action_id)
        .unwrap();
    let updated_configuration = updated_action.configuration.unwrap();
    assert_eq!(
        updated_configuration.appearance.as_ref().unwrap().label,
        None
    );
    let updated_definition = updated_configuration.definition.unwrap();
    assert_eq!(
        updated_definition.value,
        Some(terminal_action_definition::Value::Text(
            TerminalTextAction {
                text: "ls".to_owned(),
                submit: false
            }
        ))
    );
    let layouts = command_palette
        .get_terminal_layouts(mimux_wire::pb::GetTerminalLayoutsRequest {})
        .await
        .unwrap()
        .into_inner();
    let default_layout_id = layouts.default_terminal_layout_id;
    let layout = layouts
        .layouts
        .into_iter()
        .find(|layout| layout.terminal_layout_id == default_layout_id)
        .unwrap()
        .configuration
        .unwrap();
    let menu_id = layout.cmd_palette_menu_id;
    let keybar_id = layout.terminal_keybar_id;
    let profile_palette = command_palette
        .get_command_palette_menu_graph(GetCommandPaletteMenuGraphRequest {
            cmd_palette_menu_id: menu_id,
        })
        .await
        .unwrap()
        .into_inner()
        .command_palette
        .unwrap();
    command_palette
        .replace_command_palette_menu_graph(ReplaceCommandPaletteMenuGraphRequest {
            cmd_palette_menu_id: menu_id,
            root_command_palette_menu_id: profile_palette.root_command_palette_menu_id,
            menus: profile_palette.menus,
        })
        .await
        .unwrap();
    let default_keybar = command_palette
        .get_terminal_keybar(GetTerminalKeybarRequest {
            terminal_keybar_id: keybar_id,
        })
        .await
        .unwrap()
        .into_inner()
        .keybar
        .unwrap();
    assert_eq!(default_keybar.actions.len(), 12);
    let escape = built_in_action(&mut command_palette, TerminalBuiltInAction::Escape).await;
    let paste = built_in_action(&mut command_palette, TerminalBuiltInAction::PasteClipboard).await;
    assert_eq!(default_keybar.actions[0], escape.terminal_action_id);
    command_palette
        .replace_terminal_keybar(ReplaceTerminalKeybarRequest {
            terminal_keybar_id: keybar_id,
            title: None,
            actions: vec![paste.terminal_action_id, action_id],
        })
        .await
        .unwrap();
    let placement_context = command_palette
        .get_terminal_action_placements(GetTerminalActionPlacementsRequest {
            terminal_action_id: action_id,
        })
        .await
        .unwrap()
        .into_inner()
        .placements
        .unwrap();
    assert_eq!(
        placement_context.keybars.len(),
        4,
        "Default, Mobile and the two tool keybars"
    );
    assert_eq!(
        placement_context
            .placement
            .as_ref()
            .unwrap()
            .terminal_keybar_ids,
        [keybar_id]
    );
    assert_eq!(
        placement_context
            .placement
            .as_ref()
            .unwrap()
            .command_palette_menu_ids,
        Vec::<i64>::new()
    );
    command_palette
        .replace_terminal_action_placements(ReplaceTerminalActionPlacementsRequest {
            terminal_action_id: action_id,
            placement: Some(TerminalActionPlacement {
                command_palette_menu_ids: vec![profile_palette.root_command_palette_menu_id],
                terminal_keybar_ids: vec![keybar_id],
            }),
        })
        .await
        .unwrap();
    let placed = command_palette
        .get_terminal_action_placements(GetTerminalActionPlacementsRequest {
            terminal_action_id: action_id,
        })
        .await
        .unwrap()
        .into_inner()
        .placements
        .unwrap()
        .placement
        .unwrap();
    assert_eq!(
        placed.command_palette_menu_ids,
        [profile_palette.root_command_palette_menu_id]
    );
    assert_eq!(placed.terminal_keybar_ids, [keybar_id]);
    let in_use = command_palette
        .delete_terminal_action(DeleteTerminalActionRequest {
            terminal_action_id: action_id,
        })
        .await
        .unwrap_err();
    assert_eq!(in_use.code(), Code::FailedPrecondition);
    assert_eq!(detail(&in_use).reason(), ErrorReason::TerminalActionInUse);
    command_palette
        .replace_terminal_action_placements(ReplaceTerminalActionPlacementsRequest {
            terminal_action_id: action_id,
            placement: Some(TerminalActionPlacement {
                command_palette_menu_ids: Vec::new(),
                terminal_keybar_ids: Vec::new(),
            }),
        })
        .await
        .unwrap();
    command_palette
        .delete_terminal_action(DeleteTerminalActionRequest {
            terminal_action_id: action_id,
        })
        .await
        .unwrap();

    let mut terminal = TerminalSessionServiceClient::new(channel);
    let live_sessions = terminal
        .list_terminal_sessions(ListTerminalSessionsRequest {})
        .await
        .unwrap()
        .into_inner()
        .session_names;
    assert_eq!(live_sessions, Vec::<String>::new());
    let unavailable = terminal
        .check_terminal_session(CheckTerminalSessionRequest {
            host: None,
            session_name: "work".to_owned(),
        })
        .await
        .unwrap_err();
    assert_eq!(unavailable.code(), Code::Unavailable);
    assert_eq!(
        detail(&unavailable).reason(),
        ErrorReason::TerminalUnavailable
    );

    let rest = reqwest::Client::new()
        .get(format!("http://127.0.0.1:{}/profiles", server.port()))
        .header("accept", "application/json")
        .send()
        .await
        .unwrap();
    assert_eq!(rest.status(), reqwest::StatusCode::NOT_FOUND);
}
