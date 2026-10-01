#![cfg(target_os = "linux")]

use std::{fs, net::TcpListener, thread, time::Duration};

mod support;

use support::{CliFixture, MimuxServerFixture, TestResult, enabled_config};

fn stdout(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn help_exposes_the_installation_and_access_commands() -> TestResult {
    let output = CliFixture::new()?.run(&["--help"])?;

    assert!(output.status.success(), "stderr: {}", stderr(&output));
    let help = stdout(&output);
    for command in [
        "setup",
        "up",
        "down",
        "status",
        "autostart",
        "tailscale",
        "connect",
        "lan",
        "pair",
        "devices",
        "project",
    ] {
        assert!(help.contains(command), "missing command {command}: {help}");
    }
    assert!(!help.contains("doctor"));
    Ok(())
}

#[test]
fn project_add_help_describes_the_json_payload() -> TestResult {
    let fixture = CliFixture::new()?;
    let output = fixture.run(&["project", "add", "--help"])?;

    assert!(output.status.success(), "stderr: {}", stderr(&output));
    let help = stdout(&output);
    assert!(help.contains("<JSON_PAYLOAD>"), "{help}");
    assert!(help.contains("--json"), "{help}");
    assert!(help.contains(r#""id":"MUX""#), "{help}");
    assert!(help.contains("mux_session_name"), "{help}");
    assert!(output.stderr.is_empty());
    assert!(fixture.command_log().is_empty());
    Ok(())
}

#[test]
fn project_add_rejects_invalid_payloads_before_effects() -> TestResult {
    let fixture = CliFixture::new()?;
    let isolation = tempfile::tempdir()?;
    let valid = serde_json::json!({
        "id": "MUX",
        "display_name": "Mimux",
        "directory": "/srv/mimux",
        "mux_session_name": "mimux",
    });
    let mut payloads = vec![
        "{".to_owned(),
        "[]".to_owned(),
        "null".to_owned(),
        "{}".to_owned(),
        r#"["MUX","Mimux","/srv/mimux","mimux"]"#.to_owned(),
        r#"{"id":"MUX","id":"TEST","display_name":"Mimux","directory":"/srv/mimux","mux_session_name":"mimux"}"#.to_owned(),
    ];
    for (field, value) in [
        ("id", serde_json::json!("M1")),
        ("display_name", serde_json::json!("")),
        ("directory", serde_json::json!("relative/path")),
        ("mux_session_name", serde_json::json!("bad:name")),
        ("color", serde_json::json!("red")),
        ("viewable_extensions", serde_json::json!(["../md"])),
        ("file_ignore_mode", serde_json::json!("invalid")),
        ("push_notifications", serde_json::json!("invalid")),
        ("profile_id", serde_json::json!(0)),
        (
            "upload_directory",
            serde_json::json!({"kind": "relative", "path": "../uploads"}),
        ),
        (
            "terminal_layout",
            serde_json::json!({"terminal_layout_id": 0}),
        ),
        ("project_id", serde_json::json!("MUX")),
        ("unknown_field", serde_json::json!(true)),
    ] {
        let mut invalid = valid.clone();
        invalid[field] = value;
        payloads.push(invalid.to_string());
    }
    for payload in payloads {
        let output = fixture
            .command()?
            .env("MIMUX_DATABASE_PATH", isolation.path().join("missing.db"))
            .args(["project", "add", &payload])
            .output()?;
        assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
        assert!(output.stdout.is_empty());
        assert!(stderr(&output).contains("JSON_PAYLOAD"));
        assert!(!stderr(&output).contains("host credential"));
    }
    let missing = fixture.run(&["project", "add"])?;
    assert_eq!(missing.status.code(), Some(2));
    assert!(missing.stdout.is_empty());
    assert!(fixture.command_log().is_empty());
    assert!(!isolation.path().join("missing.db").exists());
    Ok(())
}

#[test]
fn tailscale_enable_does_not_require_a_running_mimux_server() -> TestResult {
    let fixture = CliFixture::new()?;

    let output = fixture.run(&["tailscale", "enable"])?;

    assert!(output.status.success(), "stderr: {}", stderr(&output));
    assert!(stdout(&output).contains("https://box.example.ts.net"));
    let log = fixture.command_log();
    assert!(log.contains("serve --bg --https=443 --set-path=/ http://127.0.0.1:7681"));
    assert!(!log.contains("mimux-server"));
    Ok(())
}

#[test]
fn tailscale_status_rejects_a_foreign_root_handler() -> TestResult {
    let fixture = CliFixture::new()?;
    fixture.write_serve_config(
        r#"{"TCP":{"443":{"HTTPS":true}},"Web":{"box.example.ts.net:443":{"Handlers":{"/":{"Proxy":"http://127.0.0.1:9000"}}}}}"#,
    )?;

    let output = fixture.run(&["tailscale", "status", "--json"])?;

    assert_eq!(output.status.code(), Some(4), "stderr: {}", stderr(&output));
    let report: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["state"], "conflict");
    Ok(())
}

#[test]
fn tailscale_status_reports_disabled_as_structured_nonzero_state() -> TestResult {
    let fixture = CliFixture::new()?;

    let output = fixture.run(&["tailscale", "status", "--json"])?;

    assert_eq!(output.status.code(), Some(3), "stderr: {}", stderr(&output));
    let report: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["state"], "disabled");
    assert!(output.stderr.is_empty());
    Ok(())
}

#[test]
fn tailscale_status_reports_typed_prerequisites_from_structured_node_state() -> TestResult {
    for (pointer, value, expected) in [
        (
            "/BackendState",
            serde_json::json!("NeedsLogin not installed MagicDNS"),
            "not_connected",
        ),
        ("/Self", serde_json::Value::Null, "node_missing"),
        ("/Self/Online", serde_json::json!(false), "not_connected"),
        ("/Self/DNSName", serde_json::json!(""), "dns_unavailable"),
        (
            "/CurrentTailnet/MagicDNSEnabled",
            serde_json::json!(false),
            "dns_unavailable",
        ),
        ("/Self/CapMap", serde_json::json!({}), "https_unavailable"),
        ("/CertDomains", serde_json::json!([]), "https_unavailable"),
    ] {
        let fixture = CliFixture::new()?;
        let mut node = serde_json::json!({
            "BackendState": "Running",
            "Self": {"Online": true, "DNSName": "box.example.ts.net.", "CapMap": {"https": null}},
            "CurrentTailnet": {"MagicDNSEnabled": true},
            "CertDomains": ["box.example.ts.net"]
        });
        *node.pointer_mut(pointer).unwrap() = value;
        fixture.write_node_status(&node)?;
        let output = fixture.run(&["tailscale", "status", "--json"])?;
        assert_eq!(output.status.code(), Some(5), "{}", stderr(&output));
        let report: serde_json::Value = serde_json::from_slice(&output.stdout)?;
        assert_eq!(report["state"], "unavailable");
        assert_eq!(report["code"], expected);
        assert!(!report["reason"].as_str().unwrap().is_empty());
        assert!(output.stderr.is_empty());
        assert!(!fixture.command_log().contains("serve --bg"));
    }
    Ok(())
}

#[test]
fn tailscale_status_reports_missing_old_and_failed_executables_without_reading_diagnostics()
-> TestResult {
    let fixture = CliFixture::new()?;
    let empty_path = tempfile::tempdir()?;
    let missing = fixture
        .command()?
        .env("PATH", empty_path.path())
        .args(["tailscale", "status", "--json"])
        .output()?;
    assert_eq!(missing.status.code(), Some(5));
    let report: serde_json::Value = serde_json::from_slice(&missing.stdout)?;
    assert_eq!(report["code"], "not_installed");

    for (script, expected) in [
        ("#!/bin/sh\nprintf '1.51.1\\n'\n", "version_unsupported"),
        (
            "#!/bin/sh\nprintf 'not installed offline MagicDNS too old\\n' >&2\nexit 1\n",
            "command_failed",
        ),
    ] {
        fixture.write_executable("tailscale", script)?;
        let output = fixture.run(&["tailscale", "status", "--json"])?;
        assert_eq!(output.status.code(), Some(5));
        let report: serde_json::Value = serde_json::from_slice(&output.stdout)?;
        assert_eq!(report["code"], expected);
        assert!(output.stderr.is_empty());
    }
    Ok(())
}

#[test]
fn tailscale_enable_refuses_a_foreign_root_without_mutation() -> TestResult {
    let fixture = CliFixture::new()?;
    fixture.write_serve_config(
        r#"{"TCP":{"443":{"HTTPS":true}},"Web":{"box.example.ts.net:443":{"Handlers":{"/":{"Proxy":"http://127.0.0.1:9000"}}}}}"#,
    )?;

    let output = fixture.run(&["tailscale", "enable"])?;

    assert_eq!(output.status.code(), Some(4), "stdout: {}", stdout(&output));
    assert!(stderr(&output).contains("instead"));
    assert!(!fixture.command_log().contains("serve --bg"));
    Ok(())
}

#[test]
fn tailscale_actions_report_the_resulting_state_as_versioned_json() -> TestResult {
    let fixture = CliFixture::new()?;
    let enabled = fixture.run(&["tailscale", "enable", "--json"])?;
    assert!(enabled.status.success(), "stderr: {}", stderr(&enabled));
    let report: serde_json::Value = serde_json::from_slice(&enabled.stdout)?;
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["state"], "enabled");
    assert_eq!(report["url"], "https://box.example.ts.net");
    assert_eq!(report["target"], "http://127.0.0.1:7681");

    let conflicting = CliFixture::new()?;
    conflicting.write_serve_config(
        r#"{"TCP":{"443":{"HTTPS":true}},"Web":{"box.example.ts.net:443":{"Handlers":{"/":{"Proxy":"http://127.0.0.1:9000"}}}}}"#,
    )?;
    let conflict = conflicting.run(&["tailscale", "enable", "--json"])?;
    assert_eq!(
        conflict.status.code(),
        Some(4),
        "stderr: {}",
        stderr(&conflict)
    );
    let report: serde_json::Value = serde_json::from_slice(&conflict.stdout)?;
    assert_eq!(report["state"], "conflict");
    assert!(conflict.stderr.is_empty());
    assert!(!conflicting.command_log().contains("serve --bg"));

    let empty_path = tempfile::tempdir()?;
    let unavailable = fixture
        .command()?
        .env("PATH", empty_path.path())
        .args(["tailscale", "disable", "--json"])
        .output()?;
    assert_eq!(unavailable.status.code(), Some(5));
    let report: serde_json::Value = serde_json::from_slice(&unavailable.stdout)?;
    assert_eq!(report["state"], "unavailable");
    assert_eq!(report["code"], "not_installed");
    Ok(())
}

#[test]
fn tailscale_disable_removes_only_the_mimux_root_handler() -> TestResult {
    let fixture = CliFixture::new()?;
    fixture.write_serve_config(&enabled_config(
        7681,
        Some(("/metrics", "http://127.0.0.1:9100")),
    ))?;
    fixture.write_disable_result(
        r#"{"TCP":{"443":{"HTTPS":true}},"Web":{"box.example.ts.net:443":{"Handlers":{"/metrics":{"Proxy":"http://127.0.0.1:9100"}}}}}"#,
    )?;

    let output = fixture.run(&["tailscale", "disable"])?;

    assert!(output.status.success(), "stderr: {}", stderr(&output));
    assert!(
        fixture
            .command_log()
            .contains("serve --https=443 --set-path=/ off")
    );
    let config = fixture.current_serve_config()?;
    assert_eq!(
        config["Web"]["box.example.ts.net:443"]["Handlers"]["/metrics"]["Proxy"],
        "http://127.0.0.1:9100"
    );
    assert!(config["Web"]["box.example.ts.net:443"]["Handlers"]["/"].is_null());
    Ok(())
}

#[test]
fn tailscale_disable_refuses_a_foreign_root_without_mutation() -> TestResult {
    let fixture = CliFixture::new()?;
    fixture.write_serve_config(
        r#"{"TCP":{"443":{"HTTPS":true}},"Web":{"box.example.ts.net:443":{"Handlers":{"/":{"Proxy":"http://127.0.0.1:9000"}}}}}"#,
    )?;

    let output = fixture.run(&["tailscale", "disable"])?;

    assert_eq!(output.status.code(), Some(4));
    assert!(stderr(&output).contains("left it unchanged"));
    assert!(!fixture.command_log().contains("set-path=/ off"));
    Ok(())
}

#[test]
fn server_status_finds_mimux_server_without_a_path_binary() -> TestResult {
    let fixture = CliFixture::new()?;
    let server = MimuxServerFixture::start()?;

    let output = fixture.run(&["--port", &server.port().to_string(), "status", "--json"])?;

    assert!(output.status.success(), "stderr: {}", stderr(&output));
    let report: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["state"], "healthy");
    assert_eq!(report["port"], server.port());
    assert!(fixture.command_log().is_empty());
    Ok(())
}

#[test]
fn server_status_reports_stopped_as_structured_nonzero_state() -> TestResult {
    let fixture = CliFixture::new()?;
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    drop(listener);

    let output = fixture.run(&["--port", &port.to_string(), "status", "--json"])?;

    assert_eq!(output.status.code(), Some(3), "stderr: {}", stderr(&output));
    let report: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["state"], "stopped");
    assert!(output.stderr.is_empty());
    Ok(())
}

#[test]
fn server_status_rejects_a_foreign_loopback_listener() -> TestResult {
    let fixture = CliFixture::new()?;
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();

    let output = fixture.run(&["--port", &port.to_string(), "status", "--json"])?;

    assert_eq!(output.status.code(), Some(4), "stderr: {}", stderr(&output));
    let report: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(report["state"], "unhealthy");
    assert!(
        report["reason"]
            .as_str()
            .is_some_and(|reason| reason.contains("not owned by mimux-server"))
    );
    Ok(())
}

#[test]
#[ignore = "spawned as the mimux-server process fixture"]
fn mimux_server_listener_fixture() {
    let Some(ready_file) = std::env::var_os("MIMUX_TEST_LISTENER_READY") else {
        return;
    };
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    fs::write(
        ready_file,
        listener.local_addr().unwrap().port().to_string(),
    )
    .unwrap();
    thread::sleep(Duration::from_secs(30));
}

#[test]
fn connection_commands_validate_arguments_before_effects() -> TestResult {
    let fixture = CliFixture::new()?;
    for args in [
        &["lan", "enable", "--listen-port", "0"][..],
        &["pair", "--via", "internet"][..],
        &["devices", "revoke"][..],
    ] {
        let output = fixture.run(args)?;
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
    }
    assert!(fixture.command_log().is_empty());
    for args in [
        &["connect", "--help"][..],
        &["lan", "--help"][..],
        &["pair", "--help"][..],
        &["devices", "--help"][..],
    ] {
        assert!(fixture.run(args)?.status.success());
    }
    Ok(())
}
