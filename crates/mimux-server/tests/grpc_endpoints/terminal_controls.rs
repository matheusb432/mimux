use mimux_models::terminal_controls::{
    TerminalControlFrame, TerminalControlTarget, TerminalControlVariants, TerminalControlWidget,
};
use mimux_wire::pb;

use super::*;

async fn catalog(client: &mut TerminalActionServiceClient<Channel>) -> Vec<pb::TerminalControls> {
    client
        .list_terminal_controls(pb::ListTerminalControlsRequest {})
        .await
        .unwrap()
        .into_inner()
        .controls
}

async fn appearance_catalog(
    client: &mut TerminalActionServiceClient<Channel>,
) -> Vec<pb::TerminalControlAppearance> {
    client
        .list_terminal_control_appearances(pb::ListTerminalControlAppearancesRequest {})
        .await
        .unwrap()
        .into_inner()
        .appearances
}

fn widget_appearance<'a>(
    appearances: &'a [pb::TerminalControlAppearance],
    widget: &str,
) -> &'a pb::TerminalControlAppearance {
    appearances
        .iter()
        .find(|appearance| {
            appearance.target
                == Some(pb::terminal_control_appearance::Target::Widget(
                    widget.to_owned(),
                ))
        })
        .unwrap()
}

fn action_appearance(
    appearances: &[pb::TerminalControlAppearance],
    terminal_action_id: i64,
) -> Option<&pb::TerminalControlAppearance> {
    appearances.iter().find(|appearance| {
        appearance.target
            == Some(pb::terminal_control_appearance::Target::TerminalActionId(
                terminal_action_id,
            ))
    })
}

fn arrangement() -> pb::TerminalControlVariants {
    let mut variants = TerminalControlVariants::default();
    let hidden = variants.variant_mut(false);
    hidden.remove(TerminalControlTarget::Widget(
        TerminalControlWidget::KeyboardJoystick,
    ));
    hidden
        .add(TerminalControlTarget::Widget(
            TerminalControlWidget::KeyboardDpad,
        ))
        .unwrap();
    hidden
        .add(TerminalControlTarget::Widget(
            TerminalControlWidget::ArrowKeys,
        ))
        .unwrap();
    hidden
        .add(TerminalControlTarget::Widget(
            TerminalControlWidget::SessionNavigation,
        ))
        .unwrap();
    hidden.restore(
        TerminalControlFrame::try_new(640.0, 400.0).unwrap(),
        TerminalControlFrame::try_new(640.0, 800.0).unwrap(),
    );
    variants
        .variant_mut(true)
        .remove(TerminalControlTarget::Widget(
            TerminalControlWidget::ScrollRoller,
        ));
    (&variants).into()
}

async fn save(
    client: &mut TerminalActionServiceClient<Channel>,
    id: i64,
    revision: i64,
    changes: pb::TerminalControlsChanges,
) -> Result<tonic::Response<pb::UpdateTerminalControlsResponse>, Status> {
    client
        .update_terminal_controls(pb::UpdateTerminalControlsRequest {
            terminal_controls_id: id,
            expected_revision: revision,
            changes: Some(changes),
        })
        .await
}

#[tokio::test]
async fn controls_survive_restart_and_layout_references_protect_deletion() {
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let mut client = TerminalActionServiceClient::new(connect(server.port()).await);
    let initial = catalog(&mut client).await;
    let seeded = Some((&TerminalControlVariants::default()).into());
    for title in ["Default", "gtl", "pwf", "Mobile"] {
        let controls = initial.iter().find(|entry| entry.title == title).unwrap();
        if title == "Mobile" {
            assert!(controls.variants.is_some());
            assert_ne!(controls.variants, seeded);
        } else {
            assert_eq!(controls.variants, seeded);
        }
    }
    let variants = arrangement();
    let id = client
        .create_terminal_controls(pb::CreateTerminalControlsRequest {
            title: "Writing".into(),
            variants: Some(variants.clone()),
        })
        .await
        .unwrap()
        .into_inner()
        .terminal_controls_id;
    let layout = client
        .get_terminal_layouts(pb::GetTerminalLayoutsRequest {})
        .await
        .unwrap()
        .into_inner()
        .default_terminal_layout_id;
    assign(&mut client, layout, id).await;
    assert_eq!(
        client
            .delete_terminal_controls(pb::DeleteTerminalControlsRequest {
                terminal_controls_id: id,
                expected_revision: 1
            })
            .await
            .unwrap_err()
            .code(),
        Code::FailedPrecondition
    );
    save(
        &mut client,
        id,
        1,
        pb::TerminalControlsChanges {
            title: Some("Work".into()),
            variants: None,
        },
    )
    .await
    .unwrap();
    drop(client);
    drop(server);
    let restarted = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let mut client = TerminalActionServiceClient::new(connect(restarted.port()).await);
    let saved = catalog(&mut client)
        .await
        .into_iter()
        .find(|controls| controls.terminal_controls_id == id)
        .unwrap();
    assert_eq!(saved.title, "Work");
    assert_eq!(saved.revision, 2);
    assert_eq!(saved.variants, Some(variants));
    let layouts = client
        .get_terminal_layouts(pb::GetTerminalLayoutsRequest {})
        .await
        .unwrap()
        .into_inner();
    assert_eq!(
        layouts
            .layouts
            .iter()
            .find(|entry| entry.terminal_layout_id == layout)
            .unwrap()
            .configuration
            .as_ref()
            .unwrap()
            .terminal_controls_id,
        id
    );
    assign(&mut client, layout, 1).await;
    client
        .delete_terminal_controls(pb::DeleteTerminalControlsRequest {
            terminal_controls_id: id,
            expected_revision: 2,
        })
        .await
        .unwrap();
    assert_eq!(catalog(&mut client).await, initial);
}

#[tokio::test]
async fn control_appearances_have_target_defaults_and_persist_global_updates() {
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let mut client = TerminalActionServiceClient::new(connect(server.port()).await);
    let initial = appearance_catalog(&mut client).await;
    assert_eq!(
        widget_appearance(&initial, "keyboard_joystick").opacity_behavior,
        pb::TerminalControlOpacityBehavior::Translucent as i32
    );
    assert_eq!(
        widget_appearance(&initial, "keyboard_dpad").opacity_behavior,
        pb::TerminalControlOpacityBehavior::Translucent as i32
    );
    assert_eq!(
        widget_appearance(&initial, "arrow_keys").opacity_behavior,
        pb::TerminalControlOpacityBehavior::Translucent as i32
    );
    assert_eq!(
        widget_appearance(&initial, "command_menu").opacity_behavior,
        pb::TerminalControlOpacityBehavior::Opaque as i32
    );
    assert_eq!(
        widget_appearance(&initial, "scroll_roller").opacity_behavior,
        pb::TerminalControlOpacityBehavior::TranslucentUntilInteraction as i32
    );
    assert_eq!(
        widget_appearance(&initial, "quick_read").opacity_behavior,
        pb::TerminalControlOpacityBehavior::TranslucentUntilInteraction as i32
    );
    let arrow_keys = widget_appearance(&initial, "arrow_keys");
    let update = pb::UpdateTerminalControlAppearanceRequest {
        target: Some(
            pb::update_terminal_control_appearance_request::Target::Widget("arrow_keys".into()),
        ),
        expected_revision: arrow_keys.revision,
        opacity_behavior: pb::TerminalControlOpacityBehavior::Opaque as i32,
    };
    client
        .update_terminal_control_appearance(update.clone())
        .await
        .unwrap();
    // A retried desired state is idempotent even after its observed revision becomes stale.
    client
        .update_terminal_control_appearance(update)
        .await
        .unwrap();
    let stale = client
        .update_terminal_control_appearance(pb::UpdateTerminalControlAppearanceRequest {
            target: Some(
                pb::update_terminal_control_appearance_request::Target::Widget("arrow_keys".into()),
            ),
            expected_revision: arrow_keys.revision,
            opacity_behavior: pb::TerminalControlOpacityBehavior::Translucent as i32,
        })
        .await
        .unwrap_err();
    assert_eq!(stale.code(), Code::Aborted);
    drop(client);
    drop(server);

    let restarted = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let mut client = TerminalActionServiceClient::new(connect(restarted.port()).await);
    let saved = appearance_catalog(&mut client).await;
    assert_eq!(
        widget_appearance(&saved, "arrow_keys").opacity_behavior,
        pb::TerminalControlOpacityBehavior::Opaque as i32
    );
    assert_eq!(widget_appearance(&saved, "arrow_keys").revision, 2);
}

#[tokio::test]
async fn terminal_action_controls_use_the_default_and_delete_with_the_action() {
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let mut client = TerminalActionServiceClient::new(connect(server.port()).await);
    let action = client
        .create_terminal_action(pb::CreateTerminalActionRequest {
            configuration: Some(pb::TerminalActionConfiguration {
                appearance: Some(pb::TerminalActionAppearance {
                    label: Some("Appearance lifecycle".into()),
                    icon: "terminal".into(),
                    color: None,
                }),
                definition: Some(pb::TerminalActionDefinition {
                    value: Some(pb::terminal_action_definition::Value::Text(
                        pb::TerminalTextAction {
                            text: "appearance lifecycle".into(),
                            submit: true,
                        },
                    )),
                }),
            }),
        })
        .await
        .unwrap()
        .into_inner()
        .terminal_action_id;
    assert_eq!(
        action_appearance(&appearance_catalog(&mut client).await, action)
            .unwrap()
            .opacity_behavior,
        pb::TerminalControlOpacityBehavior::TranslucentUntilInteraction as i32
    );
    client
        .delete_terminal_action(pb::DeleteTerminalActionRequest {
            terminal_action_id: action,
        })
        .await
        .unwrap();
    assert!(action_appearance(&appearance_catalog(&mut client).await, action).is_none());
}

#[tokio::test]
async fn controls_save_both_variants_atomically_and_reject_stale_or_invalid_edits() {
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let mut client = TerminalActionServiceClient::new(connect(server.port()).await);
    let variants = arrangement();
    save(
        &mut client,
        1,
        1,
        pb::TerminalControlsChanges {
            title: None,
            variants: Some(variants.clone()),
        },
    )
    .await
    .unwrap();
    let saved = catalog(&mut client).await;
    assert_eq!(saved[0].variants, Some(variants.clone()));
    assert_eq!(saved[0].revision, 2);
    let stale = save(
        &mut client,
        1,
        1,
        pb::TerminalControlsChanges {
            title: Some("Stale".into()),
            variants: Some((&TerminalControlVariants::default()).into()),
        },
    )
    .await
    .unwrap_err();
    assert_eq!(stale.code(), Code::Aborted);
    assert_eq!(
        detail(&stale).reason,
        pb::ErrorReason::TerminalControlsConflict as i32
    );
    let mut missing_action = variants.clone();
    missing_action
        .keyboard_shown
        .as_mut()
        .unwrap()
        .placements
        .push(pb::TerminalControlPlacement {
            target: Some(pb::terminal_control_placement::Target::TerminalActionId(
                i64::MAX,
            )),
            x: 12.0,
            y: 16.0,
        });
    assert_eq!(
        save(
            &mut client,
            1,
            2,
            pb::TerminalControlsChanges {
                title: Some("Must roll back".into()),
                variants: Some(missing_action)
            }
        )
        .await
        .unwrap_err()
        .code(),
        Code::NotFound
    );
    assert_eq!(catalog(&mut client).await, saved);
    let mut nonfinite = variants.clone();
    nonfinite.keyboard_hidden.as_mut().unwrap().placements[0].x = f64::NAN;
    let mut duplicated = variants.clone();
    let hidden = duplicated.keyboard_hidden.as_mut().unwrap();
    hidden.placements.push(hidden.placements[0].clone());
    let mut over_limit = variants;
    let shown = over_limit.keyboard_shown.as_mut().unwrap();
    shown.placements = vec![shown.placements[0].clone(); 13];
    for invalid in [nonfinite, duplicated, over_limit] {
        assert_eq!(
            save(
                &mut client,
                1,
                2,
                pb::TerminalControlsChanges {
                    title: None,
                    variants: Some(invalid)
                }
            )
            .await
            .unwrap_err()
            .code(),
            Code::InvalidArgument
        );
    }
    assert_eq!(catalog(&mut client).await, saved);
}

async fn assign(client: &mut TerminalActionServiceClient<Channel>, layout: i64, controls: i64) {
    client
        .update_terminal_layout(pb::UpdateTerminalLayoutRequest {
            terminal_layout_id: layout,
            changes: Some(pb::TerminalLayoutChanges {
                terminal_controls_id: Some(controls),
                ..Default::default()
            }),
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn floating_action_references_prevent_deletion_until_removed() {
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let mut client = TerminalActionServiceClient::new(connect(server.port()).await);
    let action = client
        .create_terminal_action(pb::CreateTerminalActionRequest {
            configuration: Some(pb::TerminalActionConfiguration {
                appearance: Some(pb::TerminalActionAppearance {
                    label: Some("Hello".into()),
                    icon: "terminal".into(),
                    color: None,
                }),
                definition: Some(pb::TerminalActionDefinition {
                    value: Some(pb::terminal_action_definition::Value::Text(
                        pb::TerminalTextAction {
                            text: "hello, world".into(),
                            submit: true,
                        },
                    )),
                }),
            }),
        })
        .await
        .unwrap()
        .into_inner()
        .terminal_action_id;
    let mut variants = TerminalControlVariants::default();
    variants
        .variant_mut(false)
        .add(TerminalControlTarget::Action(
            mimux_models::TerminalActionId::try_new(action).unwrap(),
        ))
        .unwrap();
    save(
        &mut client,
        1,
        1,
        pb::TerminalControlsChanges {
            title: None,
            variants: Some((&variants).into()),
        },
    )
    .await
    .unwrap();
    assert_eq!(
        client
            .delete_terminal_action(pb::DeleteTerminalActionRequest {
                terminal_action_id: action
            })
            .await
            .unwrap_err()
            .code(),
        Code::FailedPrecondition
    );
    save(
        &mut client,
        1,
        2,
        pb::TerminalControlsChanges {
            title: None,
            variants: Some((&TerminalControlVariants::default()).into()),
        },
    )
    .await
    .unwrap();
    client
        .delete_terminal_action(pb::DeleteTerminalActionRequest {
            terminal_action_id: action,
        })
        .await
        .unwrap();
}
