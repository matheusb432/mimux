//! Terminal actions, graphs, controls, and layouts edited through the API against the observed
//! configuration.

use super::*;

#[test]
fn terminal_action_api_edits_use_the_observed_configuration() -> TestResult {
    use serde_json::json;

    let fixture = Fixture::new()?;
    let server = fixture.start_server()?;
    let port = server.port;
    let action = result_id(&fixture.api_json(port, &["terminal", "action", "add", r#"{"appearance":{"label":"List files","icon":"folder"},"definition":{"kind":"text","text":"ls","submit":true}}"#, "--json"])?)?;
    let original = fixture.api_json(port, &["terminal", "action", "get", &action])?;
    let edited = json!({"configuration": {"appearance": {"label": "Print directory", "icon": "terminal"}, "definition": {"kind": "text", "text": "pwd", "submit": true}}, "configuration_observed": original["configuration"]}).to_string();
    fixture.api_success(port, &["terminal", "action", "edit", &action, &edited])?;
    fixture.api_success(port, &["terminal", "action", "edit", &action, &edited])?;
    let mut stale: serde_json::Value = serde_json::from_str(&edited)?;
    stale["configuration"]["definition"]["text"] = json!("whoami");
    fixture.api_failure(
        port,
        &["terminal", "action", "edit", &action, &stale.to_string()],
        4,
    )?;
    drop(server);
    let server = fixture.start_server()?;
    assert_eq!(
        fixture.api_json(server.port, &["terminal", "action", "get", &action])?["configuration"]["definition"]
            ["text"],
        "pwd"
    );
    fixture.api_success(server.port, &["terminal", "action", "delete", &action])?;
    fixture.api_failure(server.port, &["terminal", "action", "get", &action], 6)?;
    Ok(())
}

#[test]
fn terminal_action_and_graph_api_commands_persist_configuration_and_placements() -> TestResult {
    use serde_json::json;

    let fixture = Fixture::new()?;
    let server = fixture.start_server()?;
    let port = server.port;
    let action = result_id(&fixture.api_json(port, &["terminal", "action", "add", r#"{"appearance":{"label":"List files","icon":"folder"},"definition":{"kind":"text","text":"ls","submit":true}}"#, "--json"])?)?;
    let action_id: i64 = action.parse()?;
    let keybar = result_id(&fixture.api_json(
        port,
        &[
            "terminal",
            "keybar",
            "add",
            &json!({"title": "Work keys", "actions": [action_id, 1]}).to_string(),
            "--json",
        ],
    )?)?;
    fixture.api_success(
        port,
        &[
            "terminal",
            "keybar",
            "edit",
            &keybar,
            &json!({"title": "Work keys updated", "actions": [1, action_id]}).to_string(),
        ],
    )?;
    assert_eq!(
        fixture.api_json(port, &["terminal", "keybar", "get", &keybar])?["actions"],
        json!([1, action_id])
    );
    let menu = result_id(&fixture.api_json(port, &["terminal", "menu", "add", &json!({"root_menu_id": 1, "menus": [{"id": 1, "label": "Work menu", "icon": "terminal", "entries": [{"action_id": action_id}, {"action_id": 1}]}]}).to_string(), "--json"])?)?;
    let mut graph = fixture.api_json(port, &["terminal", "menu", "get", &menu])?;
    graph
        .as_object_mut()
        .ok_or("graph is not an object")?
        .remove("id");
    graph["menus"][0]["label"] = json!("Work menu updated");
    fixture.api_success(
        port,
        &["terminal", "menu", "edit", &menu, &graph.to_string()],
    )?;
    let keybar_id: i64 = keybar.parse()?;
    let menu_id: i64 = menu.parse()?;
    fixture.api_success(
        port,
        &[
            "terminal",
            "action",
            "place",
            &action,
            &json!({"command_palette_menu_ids": [menu_id], "terminal_keybar_ids": [keybar_id]})
                .to_string(),
        ],
    )?;
    let placement = fixture.api_json(port, &["terminal", "action", "placements", &action])?;
    assert_eq!(
        placement["placement"],
        json!({"command_palette_menu_ids": [menu_id], "terminal_keybar_ids": [keybar_id]})
    );
    fixture.api_failure(port, &["terminal", "action", "delete", &action], 4)?;
    drop(server);
    let server = fixture.start_server()?;
    let port = server.port;
    assert_eq!(
        fixture.api_json(port, &["terminal", "action", "get", &action])?["configuration"]["definition"]
            ["text"],
        "ls"
    );
    let graph = fixture.api_json(port, &["terminal", "menu", "get", &menu])?;
    assert_eq!(graph["menus"][0]["label"], "Work menu updated");
    assert_eq!(
        fixture.api_json(port, &["terminal", "keybar", "get", &keybar])?["actions"],
        json!([1, action_id])
    );
    fixture.api_success(
        port,
        &[
            "terminal",
            "action",
            "place",
            &action,
            r#"{"command_palette_menu_ids":[],"terminal_keybar_ids":[]}"#,
        ],
    )?;
    assert_eq!(
        fixture.api_json(port, &["terminal", "action", "placements", &action])?["placement"],
        json!({"command_palette_menu_ids": [], "terminal_keybar_ids": []})
    );
    fixture.api_success(port, &["terminal", "menu", "delete", &menu])?;
    fixture.api_success(port, &["terminal", "keybar", "delete", &keybar])?;
    fixture.api_success(port, &["terminal", "action", "delete", &action])?;
    for (resource, id) in [("menu", &menu), ("keybar", &keybar), ("action", &action)] {
        fixture.api_failure(port, &["terminal", resource, "get", id], 6)?;
    }
    assert!(!fixture.systemctl_log.exists());
    Ok(())
}

#[test]
fn terminal_controls_and_layout_api_commands_persist_revisions_and_defaults() -> TestResult {
    use serde_json::json;

    let fixture = Fixture::new()?;
    let server = fixture.start_server()?;
    let port = server.port;
    let defaults = fixture.api_json(port, &["terminal", "layout", "get", "1"])?;
    let variant = json!({"viewport": {"width": 390, "height": 720}, "screen": {"width": 390, "height": 844}, "placements": [{"target": {"widget": "command_menu"}, "x": 20, "y": 20}]});
    let controls = result_id(&fixture.api_json(port, &["terminal", "controls", "add", &json!({"title": "Work controls", "variants": {"keyboard_hidden": variant, "keyboard_shown": variant}}).to_string(), "--json"])?)?;
    let snapshot = fixture.api_json(port, &["terminal", "controls", "get", &controls])?;
    let update = json!({"expected_revision": snapshot["revision"], "changes": {"title": "Work controls updated"}}).to_string();
    fixture.api_success(port, &["terminal", "controls", "edit", &controls, &update])?;
    fixture.api_failure(
        port,
        &["terminal", "controls", "edit", &controls, &update],
        4,
    )?;
    let appearances = fixture.api_json(port, &["terminal", "controls", "appearances"])?;
    let appearance = appearances
        .as_array()
        .ok_or("appearances is not an array")?
        .iter()
        .find(|appearance| appearance["target"]["widget"] == "command_menu")
        .ok_or("command menu appearance is missing")?;
    let update = json!({"target": appearance["target"], "expected_revision": appearance["revision"], "opacity_behavior": "translucent"}).to_string();
    fixture.api_success(port, &["terminal", "controls", "appearance", &update])?;
    fixture.api_success(port, &["terminal", "controls", "appearance", &update])?;
    let mut stale: serde_json::Value = serde_json::from_str(&update)?;
    stale["opacity_behavior"] = json!("opaque");
    fixture.api_failure(
        port,
        &["terminal", "controls", "appearance", &stale.to_string()],
        4,
    )?;
    let controls_id: i64 = controls.parse()?;
    let layout = result_id(&fixture.api_json(port, &["terminal", "layout", "add", &json!({"title": "Work layout", "icon": "terminal", "color": "#f47700", "cmd_palette_menu_id": defaults["configuration"]["cmd_palette_menu_id"], "terminal_keybar_id": defaults["configuration"]["terminal_keybar_id"], "terminal_controls_id": controls_id}).to_string(), "--json"])?)?;
    fixture.api_success(
        port,
        &[
            "terminal",
            "layout",
            "edit",
            &layout,
            r##"{"title":"Work layout updated","color":"#628ee8"}"##,
        ],
    )?;
    fixture.api_success(port, &["terminal", "layout", "default", &layout])?;
    let stored = fixture.api_json(port, &["terminal", "layout", "get", &layout])?;
    assert_eq!(stored["default"], true);
    assert_eq!(stored["configuration"]["title"], "Work layout updated");
    assert_eq!(stored["configuration"]["terminal_controls_id"], controls_id);
    fixture.api_failure(port, &["terminal", "layout", "delete", &layout], 4)?;
    let revision = fixture.api_json(port, &["terminal", "controls", "get", &controls])?["revision"]
        .to_string();
    fixture.api_failure(
        port,
        &[
            "terminal",
            "controls",
            "delete",
            &controls,
            "--expected-revision",
            &revision,
        ],
        4,
    )?;
    drop(server);
    let server = fixture.start_server()?;
    let port = server.port;
    assert_eq!(
        fixture.api_json(port, &["terminal", "layout", "get", &layout])?,
        stored
    );
    assert_eq!(
        fixture.api_json(port, &["terminal", "controls", "get", &controls])?["title"],
        "Work controls updated"
    );
    fixture.api_success(port, &["terminal", "layout", "default", "1"])?;
    fixture.api_success(port, &["terminal", "layout", "delete", &layout])?;
    fixture.api_success(
        port,
        &[
            "terminal",
            "controls",
            "delete",
            &controls,
            "--expected-revision",
            &revision,
        ],
    )?;
    for (resource, id) in [("layout", &layout), ("controls", &controls)] {
        fixture.api_failure(port, &["terminal", resource, "get", id], 6)?;
    }
    assert!(!fixture.systemctl_log.exists());
    Ok(())
}
