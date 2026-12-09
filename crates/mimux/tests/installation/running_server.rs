//! Commands that report on or control a running server: configured apps, resource monitors, the
//! events browsers report, and connections.

use super::*;

#[test]
fn apps_list_reports_each_configured_app_through_the_running_server() -> TestResult {
    let fixture = Fixture::new()?;
    let ready = fixture.directory.path().join("ready.sock");
    let _listener = std::os::unix::net::UnixListener::bind(&ready)?;
    fs::create_dir_all(fixture.config.parent().ok_or("config has no parent")?)?;
    fs::write(
        &fixture.config,
        format!(
            "[[apps]]\nid = \"notes\"\nname = \"Notes\"\nsocket = \"{}\"\n\n\
             [[apps]]\nid = \"board\"\nname = \"Board\"\nsocket = \"{}\"\n\
             start = [\"board\", \"serve\"]\n",
            ready.display(),
            fixture.directory.path().join("board.sock").display()
        ),
    )?;
    let server = fixture.start_server()?;

    let report = fixture.api_json(server.port, &["apps", "list", "--json"])?;

    assert_eq!(
        report,
        serde_json::json!({
            "schema_version": 1,
            "apps": [
                {"id": "notes", "name": "Notes", "state": "ready", "start_command": null},
                {"id": "board", "name": "Board", "state": "stopped", "start_command": ["board", "serve"]},
            ],
        })
    );
    let listed = fixture.api_command(server.port, &["apps", "list"])?;
    assert_eq!(
        String::from_utf8(listed.stdout)?,
        "notes :: Notes (ready)\nboard :: Board (stopped)\n"
    );
    Ok(())
}

#[test]
fn monitor_commands_start_report_stop_and_wait_through_the_running_server() -> TestResult {
    let fixture = Fixture::new()?;
    let server = fixture.start_server()?;
    let too_short = fixture.api_failure(server.port, &["monitor", "start", "--for", "10s"], 2)?;
    assert!(stderr(&too_short).contains("1 minute to 24 hours"));

    let started = fixture.api_json(
        server.port,
        &[
            "monitor", "start", "--for", "1m", "--every", "5s", "--label", "check", "--json",
        ],
    )?;
    let monitor = &started["monitor"];
    let id = monitor["id"]
        .as_str()
        .ok_or("the started monitor has no ID")?;
    assert_eq!(monitor["state"], "running");
    assert_eq!(monitor["label"], "check");
    assert_eq!(monitor["interval_seconds"], 5);

    let report = fixture.api_command(server.port, &["monitor", "report", id])?;
    assert!(report.status.success(), "{}", stderr(&report));
    let text = String::from_utf8(report.stdout)?;
    assert!(
        text.starts_with(&format!("monitor: {id} running \"check\" started ")),
        "{text}"
    );
    let report = fixture.api_json(server.port, &["monitor", "report", id, "--json"])?;
    assert_eq!(report["schema_version"], 2);
    assert_eq!(report["report"]["monitor"]["id"], id);

    let stopped = fixture.api_command(server.port, &["monitor", "stop", id])?;
    assert_eq!(
        String::from_utf8(stopped.stdout)?,
        format!("Stopped: {id}\n")
    );
    let waited = fixture.api_command(server.port, &["monitor", "wait", id])?;
    assert_eq!(waited.status.code(), Some(3), "{}", stderr(&waited));
    assert!(String::from_utf8(waited.stdout)?.starts_with(&format!("{id} stopped \"check\"")),);
    fixture.api_failure(server.port, &["monitor", "stop", id], 4)?;
    let listed = fixture.api_json(server.port, &["monitor", "list", "--json"])?;
    assert_eq!(listed["monitors"][0]["state"], "stopped");
    Ok(())
}

#[test]
fn connection_commands_control_the_running_server_without_restarting_it() -> TestResult {
    let fixture = Fixture::new()?;
    let mut server = fixture.start_server()?;
    let pid = server.child.id();
    let executable = Path::new(env!("CARGO_BIN_EXE_mimux"));
    let port = server.port.to_string();
    for _ in 0..2 {
        let opened = fixture.run(executable, &["--port", &port, "connect", "--no-open"])?;
        assert!(
            opened.status.success(),
            "{}",
            String::from_utf8_lossy(&opened.stderr)
        );
        assert!(String::from_utf8_lossy(&opened.stdout).contains("/settings/connections#setup="));
        assert!(server.child.try_wait()?.is_none());
        assert_eq!(server.child.id(), pid);
    }
    assert!(!fixture.systemctl_log.exists());
    let enabled = fixture.run(executable, &["--port", &port, "lan", "enable"])?;
    assert!(
        enabled.status.success(),
        "{}",
        String::from_utf8_lossy(&enabled.stderr)
    );
    let status = fixture.run(executable, &["--port", &port, "lan", "status", "--json"])?;
    assert!(
        status.status.success(),
        "{}",
        String::from_utf8_lossy(&status.stderr)
    );
    let status: serde_json::Value = serde_json::from_slice(&status.stdout)?;
    assert_eq!(status["schema_version"], 1);
    assert_eq!(status["enabled"], true);
    let paired = fixture.run(executable, &["--port", &port, "pair", "--json"])?;
    assert!(paired.status.success(), "{}", stderr(&paired));
    let grant: serde_json::Value = serde_json::from_slice(&paired.stdout)?;
    assert_eq!(grant["schema_version"], 1);
    assert!(grant["url"].as_str().unwrap().contains("/#pair="));
    assert!(grant["expires_at_unix_seconds"].as_i64().unwrap() > 0);
    let invalid = fixture.run(
        executable,
        &["--port", &port, "pair", "--origin", "http://example.com"],
    )?;
    assert_eq!(invalid.status.code(), Some(5));
    assert!(stderr(&invalid).contains("not a reported LAN address"));
    let devices = fixture.run(executable, &["--port", &port, "devices", "list", "--json"])?;
    assert!(
        devices.status.success(),
        "{}",
        String::from_utf8_lossy(&devices.stderr)
    );
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&devices.stdout)?["devices"],
        serde_json::json!([])
    );
    let disabled = fixture.run(executable, &["--port", &port, "lan", "disable"])?;
    assert!(disabled.status.success());
    assert!(server.child.try_wait()?.is_none());
    assert_eq!(server.child.id(), pid);
    Ok(())
}

#[test]
fn monitor_clients_lists_what_browsers_reported_by_device_with_a_tally() -> TestResult {
    let fixture = Fixture::new()?;
    let server = fixture.start_server()?;
    let empty = fixture.api_json(server.port, &["monitor", "clients", "--json"])?;
    assert_eq!(empty["schema_version"], 2);
    assert_eq!(empty["devices"], serde_json::json!([]));

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_millis();
    let (lost_at, hidden_at, long_ago) = (now - 60_000, now - 30_000, now - 3 * 3_600_000);
    fixture.execute_sql(&format!(
        "INSERT INTO client_event \
         (event_key, occurred_at_unix_ms, received_at_unix_ms, page_visible, gateway, kind, detail) \
         VALUES \
         (1, {lost_at}, {now}, 1, 'tower', 'session_closed', \
          '{{\"lifetime_ms\":95000,\"close\":\"lost\",\"message\":\"Connection lost.\"}}'), \
         (2, {hidden_at}, {now}, 0, NULL, 'page_hidden', '{{}}'), \
         (3, {long_ago}, {now}, 0, NULL, 'page_hidden', '{{}}'), \
         (4, {hidden_at}, {now}, 0, NULL, 'stream_stalled', '{{}}')"
    ))?;

    let report = fixture.api_json(
        server.port,
        &["monitor", "clients", "--since", "1h", "--json"],
    )?;
    assert_eq!(report["unreadable"], 1, "{report}");
    let device = &report["devices"][0];
    assert!(device.get("device_id").is_none(), "{report}");
    assert_eq!(device["tally"]["events"], 2);
    assert_eq!(device["tally"]["sessions_lost_visible"], 1);
    assert_eq!(device["events"][0]["kind"], "session_closed");
    assert_eq!(device["events"][0]["gateway"], "tower");
    assert_eq!(
        device["events"][0]["fields"],
        serde_json::json!({"lifetime_ms": 95_000, "close": "lost", "message": "Connection lost."})
    );
    assert_eq!(device["events"][1]["kind"], "page_hidden");

    let listed = fixture.api_command(server.port, &["monitor", "clients"])?;
    let text = String::from_utf8(listed.stdout)?;
    assert!(
        text.contains("\ndevice: unpaired local client\ntally: events=3 "),
        "{text}"
    );
    assert!(
        text.contains(
            " session_closed gateway=tower lifetime=1m35s lost message=\"Connection lost.\"\n"
        ),
        "{text}"
    );
    Ok(())
}

#[test]
fn monitor_clients_lists_a_full_page_of_the_longest_logged_events() -> TestResult {
    let fixture = Fixture::new()?;
    let server = fixture.start_server()?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_millis();
    let message = "x".repeat(256);
    fixture.execute_sql(&format!(
        "WITH RECURSIVE counter(value) AS ( \
             SELECT 1 UNION ALL SELECT value + 1 FROM counter WHERE value < 500 \
         ) \
         INSERT INTO client_event \
         (event_key, occurred_at_unix_ms, received_at_unix_ms, page_visible, kind, detail) \
         SELECT value, {now}, {now}, 1, 'logged', \
         '{{\"severity\":\"error\",\"message\":\"{message}\",\"repeats\":0}}' \
         FROM counter"
    ))?;

    let report = fixture.api_json(
        server.port,
        &["monitor", "clients", "--since", "1h", "--json"],
    )?;

    let device = &report["devices"][0];
    assert_eq!(device["tally"]["events"], 500, "{}", device["tally"]);
    assert_eq!(device["events"][0]["fields"]["message"], message.as_str());
    Ok(())
}
