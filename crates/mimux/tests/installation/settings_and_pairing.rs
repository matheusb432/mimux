//! Server settings, push, and local pairing credentials through the API.

use super::*;

#[test]
fn settings_and_push_api_commands_use_the_persisted_server_state() -> TestResult {
    use serde_json::json;

    let fixture = Fixture::new()?;
    let server = fixture.start_server()?;
    let port = server.port;
    fixture.api_success(port, &["settings", "keep-awake", "off"])?;
    fixture.api_success(
        port,
        &["settings", "keep-awake-on-battery", "agents_and_terminals"],
    )?;
    fixture.api_success(port, &["settings", "file-icon-theme", "material"])?;
    fixture.api_success(
        port,
        &["settings", "terminal-tab-title", "name_and_terminal"],
    )?;
    fixture.api_success(port, &["setup"])?;
    fixture.api_success(port, &["settings", "autostart", "enable"])?;
    assert_eq!(
        fixture.api_json(port, &["settings", "get"])?["autostart_enabled"],
        true
    );
    fixture.api_success(port, &["settings", "autostart", "disable"])?;
    fixture.api_success(port, &["settings", "shell-lifecycle", "shell"])?;
    let settings = fixture.api_json(port, &["settings", "get"])?;
    assert_eq!(settings["keep_awake"], "off");
    assert_eq!(settings["keep_awake_on_battery"], "agents_and_terminals");
    assert_eq!(settings["file_icon_theme"], "material");
    assert_eq!(settings["terminal_tab_title_mode"], "name_and_terminal");
    assert_eq!(settings["configured_terminal_shell_lifecycle"], "shell");
    assert_eq!(settings["active_terminal_shell_lifecycle"], "shell");
    assert_eq!(
        fixture.count_rows("SELECT COUNT(*) FROM push_vapid_key")?,
        0
    );
    let key = fixture.api_json(port, &["push", "key"])?;
    assert_eq!(
        key["vapid_public_key"]
            .as_array()
            .ok_or("missing public key")?
            .len(),
        65
    );
    assert_eq!(
        fixture.count_rows("SELECT COUNT(*) FROM push_vapid_key")?,
        1
    );
    assert_eq!(fixture.api_json(port, &["push", "key"])?, key);
    let subscription = json!({"endpoint": "https://push.example.test/cli", "app_origin": format!("http://127.0.0.1:{port}"), "p256dh": key["vapid_public_key"], "auth": vec![1; 16]}).to_string();
    fixture.api_success(port, &["push", "register", &subscription])?;
    assert_eq!(
        fixture.count_rows("SELECT COUNT(*) FROM push_subscription")?,
        1
    );
    fixture.api_success(
        port,
        &["push", "unregister", "https://push.example.test/cli"],
    )?;
    assert_eq!(
        fixture.count_rows("SELECT COUNT(*) FROM push_subscription")?,
        0
    );
    drop(server);
    let server = fixture.start_server()?;
    assert_eq!(
        fixture.api_json(server.port, &["settings", "get"])?,
        settings
    );
    assert_eq!(fixture.api_json(server.port, &["push", "key"])?, key);
    assert!(fixture.systemctl_log.exists());
    Ok(())
}

#[test]
fn local_pairing_api_commands_issue_exchange_and_revoke_credentials() -> TestResult {
    use serde_json::json;

    let fixture = Fixture::new()?;
    let server = fixture.start_server()?;
    let port = server.port;
    let grant = fixture.api_json(port, &["pair", "--via", "local", "--json"])?;
    let credential = grant["url"]
        .as_str()
        .and_then(|url| url.split("#pair=").nth(1))
        .ok_or("pairing credential is absent")?;
    let pairing = json!({"credential": credential, "label": "CLI test"}).to_string();
    let device = fixture.api_json(port, &["devices", "pair", &pairing])?;
    assert!(
        device["cookie"]
            .as_str()
            .ok_or("missing device cookie")?
            .starts_with("mimux_session=")
    );
    assert_eq!(fixture.count_rows("SELECT COUNT(*) FROM paired_device")?, 1);
    let devices = fixture.api_json(port, &["devices", "list", "--json"])?;
    assert_eq!(devices["devices"][0]["device_id"], device["id"]);
    fixture.api_success(
        port,
        &[
            "devices",
            "revoke",
            device["id"].as_str().ok_or("missing device ID")?,
        ],
    )?;
    assert_eq!(fixture.count_rows("SELECT COUNT(*) FROM paired_device")?, 0);
    assert!(!fixture.systemctl_log.exists());
    Ok(())
}
