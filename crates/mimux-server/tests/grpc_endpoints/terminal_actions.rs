//! Covers terminal actions: colors, built-in definitions and placements, appearances, and kind
//! changes.

use super::*;

#[tokio::test(flavor = "multi_thread")]
async fn action_colors_persist_across_restart_and_can_be_changed_or_cleared() {
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let mut client = TerminalActionServiceClient::new(connect(server.port()).await);
    let mut configuration = text_configuration(Some("Colored action"), "pwd", false);
    configuration.appearance.as_mut().unwrap().color = Some(" #A0DD72 ".to_owned());
    let action_id = client
        .create_terminal_action(CreateTerminalActionRequest {
            configuration: Some(configuration.clone()),
        })
        .await
        .unwrap()
        .into_inner()
        .terminal_action_id;
    drop(client);
    drop(server);

    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let mut client = TerminalActionServiceClient::new(connect(server.port()).await);
    for expected in [Some("#a0dd72"), Some("#39a89f"), None] {
        if expected != Some("#a0dd72") {
            configuration.appearance.as_mut().unwrap().color = expected.map(str::to_owned);
            client
                .update_terminal_action(UpdateTerminalActionRequest {
                    configuration_observed: None,
                    terminal_action_id: action_id,
                    configuration: Some(configuration.clone()),
                })
                .await
                .unwrap();
        }
        let actions = client
            .list_terminal_actions(ListTerminalActionsRequest {})
            .await
            .unwrap()
            .into_inner()
            .actions;
        let saved = actions
            .into_iter()
            .find(|action| action.terminal_action_id == action_id)
            .unwrap()
            .configuration
            .unwrap();
        assert_eq!(
            saved.appearance.as_ref().unwrap().color.as_deref(),
            expected
        );
        assert_eq!(
            saved.appearance.as_ref().unwrap().icon,
            configuration.appearance.as_ref().unwrap().icon
        );
        assert_eq!(saved.definition, configuration.definition);
    }

    for color in ["orange", "#abcd", "#gg0000", ""] {
        configuration.appearance.as_mut().unwrap().color = Some(color.to_owned());
        let status = client
            .update_terminal_action(UpdateTerminalActionRequest {
                configuration_observed: None,
                terminal_action_id: action_id,
                configuration: Some(configuration.clone()),
            })
            .await
            .unwrap_err();
        assert_eq!(status.code(), Code::InvalidArgument);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn built_in_actions_share_the_catalog_placements_and_appearance_lifecycle() {
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let mut client = TerminalActionServiceClient::new(connect(server.port()).await);
    for action in [
        TerminalBuiltInAction::PreviousSession,
        TerminalBuiltInAction::NextSession,
        TerminalBuiltInAction::ToggleTasks,
        TerminalBuiltInAction::TogglePwf,
        TerminalBuiltInAction::ToggleGtl,
    ] {
        let action = built_in_action(&mut client, action).await;
        assert!(action.configuration.unwrap().appearance.is_none());
    }
    let paste = built_in_action(&mut client, TerminalBuiltInAction::PasteClipboard).await;
    let initial = paste.configuration.unwrap();
    assert!(initial.appearance.is_none());
    let desired = TerminalActionConfiguration {
        appearance: Some(TerminalActionAppearance {
            label: Some("Insert clipboard".into()),
            icon: "clipboard".into(),
            color: Some("#39a89f".into()),
        }),
        ..initial.clone()
    };
    let command = UpdateTerminalActionRequest {
        terminal_action_id: paste.terminal_action_id,
        configuration: Some(desired.clone()),
        configuration_observed: Some(initial.clone()),
    };
    for _ in 0..2 {
        client
            .update_terminal_action(command.clone())
            .await
            .unwrap();
    }
    assert_shared_built_in_placements(&mut client, paste.terminal_action_id).await;
    drop(client);
    drop(server);
    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let mut client = TerminalActionServiceClient::new(connect(server.port()).await);
    let saved = built_in_action(&mut client, TerminalBuiltInAction::PasteClipboard).await;
    assert_eq!(saved.terminal_action_id, paste.terminal_action_id);
    assert_eq!(saved.configuration.as_ref(), Some(&desired));
    let stale = client
        .update_terminal_action(UpdateTerminalActionRequest {
            configuration: Some(initial.clone()),
            ..command.clone()
        })
        .await
        .unwrap_err();
    assert_eq!(stale.code(), Code::Aborted);
    let mut icon_only = desired.clone();
    icon_only.appearance.as_mut().unwrap().label = None;
    client
        .update_terminal_action(UpdateTerminalActionRequest {
            configuration: Some(icon_only.clone()),
            configuration_observed: Some(desired),
            ..command.clone()
        })
        .await
        .unwrap();
    assert_eq!(
        built_in_action(&mut client, TerminalBuiltInAction::PasteClipboard)
            .await
            .configuration,
        Some(icon_only.clone())
    );
    let reset = UpdateTerminalActionRequest {
        configuration: Some(initial.clone()),
        configuration_observed: Some(icon_only),
        ..command
    };
    for _ in 0..2 {
        client.update_terminal_action(reset.clone()).await.unwrap();
    }
    assert_eq!(
        built_in_action(&mut client, TerminalBuiltInAction::PasteClipboard)
            .await
            .configuration,
        Some(initial)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn terminal_actions_protect_built_in_definitions_and_validate_appearances() {
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let mut client = TerminalActionServiceClient::new(connect(server.port()).await);
    let paste = built_in_action(&mut client, TerminalBuiltInAction::PasteClipboard).await;
    let configuration = paste.configuration.unwrap();
    assert_eq!(
        client
            .create_terminal_action(CreateTerminalActionRequest {
                configuration: Some(configuration.clone())
            })
            .await
            .unwrap_err()
            .code(),
        Code::InvalidArgument
    );
    assert_eq!(
        client
            .delete_terminal_action(DeleteTerminalActionRequest {
                terminal_action_id: paste.terminal_action_id
            })
            .await
            .unwrap_err()
            .code(),
        Code::FailedPrecondition
    );
    assert_eq!(
        client
            .update_terminal_action(UpdateTerminalActionRequest {
                terminal_action_id: paste.terminal_action_id,
                configuration: Some(text_configuration(Some("Changed"), "pwd", false)),
                configuration_observed: Some(configuration.clone())
            })
            .await
            .unwrap_err()
            .code(),
        Code::FailedPrecondition
    );
    for (label, icon, color) in [
        ("", "clipboard", "#39a89f"),
        ("Paste", "", "#39a89f"),
        ("Paste", "clipboard", "teal"),
    ] {
        let desired = TerminalActionConfiguration {
            appearance: Some(TerminalActionAppearance {
                label: Some(label.into()),
                icon: icon.into(),
                color: Some(color.into()),
            }),
            ..configuration.clone()
        };
        assert_eq!(
            client
                .update_terminal_action(UpdateTerminalActionRequest {
                    terminal_action_id: paste.terminal_action_id,
                    configuration: Some(desired),
                    configuration_observed: Some(configuration.clone())
                })
                .await
                .unwrap_err()
                .code(),
            Code::InvalidArgument
        );
    }
    let unknown = TerminalActionConfiguration {
        definition: Some(TerminalActionDefinition {
            value: Some(terminal_action_definition::Value::BuiltIn(999)),
        }),
        ..configuration
    };
    assert_eq!(
        client
            .create_terminal_action(CreateTerminalActionRequest {
                configuration: Some(unknown)
            })
            .await
            .unwrap_err()
            .code(),
        Code::InvalidArgument
    );
}

async fn assert_shared_built_in_placements(
    client: &mut TerminalActionServiceClient<Channel>,
    action_id: i64,
) {
    let layout = client
        .get_terminal_layouts(mimux_wire::pb::GetTerminalLayoutsRequest {})
        .await
        .unwrap()
        .into_inner()
        .layouts
        .remove(0)
        .configuration
        .unwrap();
    let graph = client
        .get_command_palette_menu_graph(GetCommandPaletteMenuGraphRequest {
            cmd_palette_menu_id: layout.cmd_palette_menu_id,
        })
        .await
        .unwrap()
        .into_inner()
        .command_palette
        .unwrap();
    let mut menu_ids = Vec::new();
    let mut keybar_ids = client
        .get_terminal_action_placements(GetTerminalActionPlacementsRequest {
            terminal_action_id: action_id,
        })
        .await
        .unwrap()
        .into_inner()
        .placements
        .unwrap()
        .placement
        .unwrap()
        .terminal_keybar_ids;
    for name in ["work", "personal"] {
        let keybar_id = client
            .create_terminal_keybar(mimux_wire::pb::CreateTerminalKeybarRequest {
                title: name.into(),
                actions: vec![action_id],
            })
            .await
            .unwrap()
            .into_inner()
            .terminal_keybar_id;
        let mut graph = graph.clone();
        graph
            .menus
            .iter_mut()
            .find(|menu| menu.command_palette_menu_id == graph.root_command_palette_menu_id)
            .unwrap()
            .label = name.into();
        let menu_id = client
            .create_command_palette_menu_graph(
                mimux_wire::pb::CreateCommandPaletteMenuGraphRequest { graph: Some(graph) },
            )
            .await
            .unwrap()
            .into_inner()
            .cmd_palette_menu_id;
        keybar_ids.push(keybar_id);
        menu_ids.push(menu_id);
    }
    let placements = client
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
    assert!(
        menu_ids
            .iter()
            .all(|id| placements.command_palette_menu_ids.contains(id))
    );
    assert_eq!(placements.terminal_keybar_ids, keybar_ids);
}

#[tokio::test(flavor = "multi_thread")]
async fn terminal_action_kind_changes_replace_the_payload_without_changing_identity() {
    use mimux_wire::pb::{TerminalKeyCombination, TerminalKeyCombinationModifier};
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let mut client = TerminalActionServiceClient::new(connect(server.port()).await);
    let initial = text_configuration(Some("Switch kind"), "pwd", true);
    let id = client
        .create_terminal_action(CreateTerminalActionRequest {
            configuration: Some(initial.clone()),
        })
        .await
        .unwrap()
        .into_inner()
        .terminal_action_id;
    let keys = TerminalActionConfiguration {
        definition: Some(TerminalActionDefinition {
            value: Some(terminal_action_definition::Value::KeyCombination(
                TerminalKeyCombination {
                    key: "l".into(),
                    modifier: Some(TerminalKeyCombinationModifier::Control.into()),
                },
            )),
        }),
        ..initial.clone()
    };
    let mut observed = initial.clone();
    for configuration in [keys, initial] {
        client
            .update_terminal_action(UpdateTerminalActionRequest {
                terminal_action_id: id,
                configuration: Some(configuration.clone()),
                configuration_observed: Some(observed),
            })
            .await
            .unwrap();
        let saved = client
            .list_terminal_actions(ListTerminalActionsRequest {})
            .await
            .unwrap()
            .into_inner()
            .actions
            .into_iter()
            .find(|action| action.terminal_action_id == id)
            .unwrap();
        assert_eq!(saved.configuration.as_ref(), Some(&configuration));
        observed = configuration;
    }
    client
        .delete_terminal_action(DeleteTerminalActionRequest {
            terminal_action_id: id,
        })
        .await
        .unwrap();
}
