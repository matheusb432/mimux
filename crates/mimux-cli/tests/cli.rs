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
    ] {
        assert!(help.contains(command), "missing command {command}: {help}");
    }
    assert!(!help.contains("doctor"));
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
