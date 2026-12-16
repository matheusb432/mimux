#![cfg(target_os = "linux")]

use std::{fs, net::TcpListener, thread, time::Duration};

use support::{CliBesideServer, CliFixture, MimuxServerFixture, TestResult, enabled_config};

use crate::support;

fn stdout(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn a_service_command_reaches_the_systemctl_stand_in_outside_the_users_session() -> TestResult {
    let fixture = CliFixture::new()?;

    let output = fixture.run(&["down"])?;

    assert!(output.status.success(), "stderr: {}", stderr(&output));
    assert_eq!(fixture.systemctl_log(), "--user status mimux\n");
    let environment = fixture.systemctl_environment()?;
    assert_eq!(
        environment
            .get("XDG_RUNTIME_DIR")
            .map(std::path::PathBuf::from),
        Some(fixture.xdg_runtime_directory())
    );
    assert_eq!(
        environment.get("HOME").map(std::path::PathBuf::from),
        Some(fixture.home())
    );
    assert!(
        !environment.contains_key("DBUS_SESSION_BUS_ADDRESS"),
        "{environment:?}"
    );
    Ok(())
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
        "uninstall",
        "connect",
        "demo",
        "pair",
        "devices",
        "project",
        "terminal",
        "profile",
        "settings",
        "push",
        "phone-card",
        "file",
        "wake",
    ] {
        assert!(help.contains(command), "missing command {command}: {help}");
    }
    assert!(lists_command(&help, "gui"), "{help}");
    assert!(lists_command(&help, "doctor"), "{help}");
    Ok(())
}

/// Whether `help` lists `command` among its subcommands.
fn lists_command(help: &str, command: &str) -> bool {
    help.lines().any(|line| {
        line.trim_start()
            .strip_prefix(command)
            .is_some_and(|rest| rest.starts_with(char::is_whitespace))
    })
}

#[test]
fn relay_commands_stay_callable_outside_help() -> TestResult {
    let fixture = CliFixture::new()?;
    let agents = stdout(&fixture.run(&["agents", "--help"])?);
    assert!(lists_command(&agents, "report"), "{agents}");
    for hidden in ["answer", "watch"] {
        assert!(!lists_command(&agents, hidden), "{hidden}: {agents}");
    }
    let terminal = stdout(&fixture.run(&["terminal", "--help"])?);
    for visible in ["list", "panes", "capture", "send", "run", "attach"] {
        assert!(lists_command(&terminal, visible), "{visible}: {terminal}");
    }
    assert!(!lists_command(&terminal, "activity"), "{terminal}");
    for relay in [
        &["agents", "answer", "--help"][..],
        &["agents", "watch", "--help"],
        &["terminal", "activity", "watch", "--help"],
    ] {
        let output = fixture.run(relay)?;
        assert!(output.status.success(), "{relay:?}: {}", stderr(&output));
    }
    assert_eq!(fixture.command_log(), "");
    Ok(())
}

#[test]
fn terminal_input_is_parsed_before_effects() -> TestResult {
    let fixture = CliFixture::new()?;
    for arguments in [
        &["terminal", "send", "work"][..],
        &["terminal", "send", "work", "--key", "Hyper"],
        &["terminal", "capture", "work", "--lines", "0"],
        &["terminal", "run", "--session", "work", "--", "ls\nrm -rf x"],
        &["terminal", "run", "--project", "MUX", "--", "  "],
        &["terminal", "run", "--scratch", "pwf", "--", "ls"],
        &["terminal", "scratch", "scratch-work"],
    ] {
        let output = fixture.run(arguments)?;
        assert_eq!(output.status.code(), Some(2), "{arguments:?}");
        assert_eq!(output.stdout, b"", "{arguments:?}");
        assert!(
            !stderr(&output).contains("reading configuration"),
            "{arguments:?}"
        );
    }
    assert_eq!(fixture.command_log(), "");
    Ok(())
}

#[test]
fn wake_parses_its_host_before_effects() -> TestResult {
    let fixture = CliFixture::new()?;
    for arguments in [
        &["wake"][..],
        &["wake", "-oProxyCommand=x"],
        &["wake", "a:b"],
        &["wake", "--qr", "desk"],
        &["wake", "--qr", "--wait"],
    ] {
        let output = fixture.run(arguments)?;
        assert_eq!(output.status.code(), Some(2), "{arguments:?}");
        assert_eq!(output.stdout, b"", "{arguments:?}");
    }
    assert_eq!(fixture.command_log(), "");
    Ok(())
}

#[test]
fn wake_qr_uses_the_installed_computer_list_writer_without_a_running_service() -> TestResult {
    let fixture = CliFixture::new()?;
    let installed = CliBesideServer::new()?;
    let output = fixture
        .command_of(&installed.cli())?
        .args(["wake", "--qr"])
        .output()?;
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(fixture.command_log(), "phone-computers --qr\n");
    Ok(())
}

#[test]
fn gui_offers_only_the_settings_picker() -> TestResult {
    let fixture = CliFixture::new()?;
    let output = fixture.run(&["gui", "--help"])?;
    assert!(output.status.success(), "{}", stderr(&output));
    let help = stdout(&output);
    assert!(lists_command(&help, "settings"), "{help}");
    for retired in [
        "open",
        "setup",
        "stop",
        "status",
        "companion",
        "remote-attach",
    ] {
        assert!(!help.contains(retired), "{retired}: {help}");
    }
    let output = fixture.run(&["gui", "settings", "--help"])?;
    assert!(output.status.success(), "{}", stderr(&output));
    for expected in ["--section", "gui.settings.keys"] {
        assert!(stdout(&output).contains(expected), "{}", stdout(&output));
    }
    assert_eq!(fixture.command_log(), "");
    Ok(())
}

#[test]
fn ghostty_stays_a_hidden_alias_of_gui() -> TestResult {
    let fixture = CliFixture::new()?;
    let help = stdout(&fixture.run(&["--help"])?);
    assert!(!help.contains("ghostty"), "{help}");
    let alias = fixture.run(&["ghostty", "settings", "--help"])?;
    assert!(alias.status.success(), "{}", stderr(&alias));
    let gui = fixture.run(&["gui", "settings", "--help"])?;
    assert_eq!(
        stdout(&alias).replace("mimux ghostty", "mimux gui"),
        stdout(&gui)
    );
    assert_eq!(fixture.command_log(), "");
    Ok(())
}

#[test]
fn gui_settings_rejects_redirected_streams_before_terminal_effects() -> TestResult {
    let fixture = CliFixture::new()?;
    let root = tempfile::tempdir()?;
    fs::create_dir_all(root.path().join("config"))?;
    fixture.write_executable(
        "fc-list",
        "#!/bin/sh\nprintf 'fc-list\\n' >> \"$MIMUX_TEST_LOG\"\nprintf 'monospace\\n'\n",
    )?;
    for command in ["gui", "ghostty"] {
        let output = fixture
            .command()?
            .current_dir(root.path())
            .env("MIMUX_CONFIG", root.path().join("config/config.toml"))
            .env("MIMUX_DATABASE_PATH", root.path().join("state.db"))
            .env("XDG_CONFIG_HOME", root.path().join("config"))
            .env(
                "DBUS_SESSION_BUS_ADDRESS",
                format!("unix:path={}/no-bus", root.path().display()),
            )
            .args([command, "settings"])
            .stdin(std::process::Stdio::null())
            .output()?;

        assert_eq!(
            output.status.code(),
            Some(2),
            "{command}: {}",
            stderr(&output)
        );
        assert!(stderr(&output).contains("requires an interactive terminal"));
        assert_eq!(output.stdout, b"");
        assert!(!output.stderr.contains(&0x1b));
    }
    assert_eq!(fixture.command_log(), "");
    assert!(!root.path().join("state.db").exists());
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
    assert_eq!(output.stderr, Vec::<u8>::new());
    assert_eq!(fixture.command_log(), "");
    Ok(())
}

#[test]
fn project_and_profile_mutations_reject_invalid_inputs_before_effects() -> TestResult {
    reject_invalid_mutations(&[
        &["project", "edit", "MUX", "{}"],
        &["project", "edit", "MUX", r#"{"directory":null}"#],
        &["project", "edit", "MUX", r#"{"color":"red"}"#],
        &[
            "project",
            "edit",
            "MUX",
            r#"{"terminal_layout":{"terminal_layout_id":0}}"#,
        ],
        &[
            "project",
            "appearance",
            "MUX",
            r#"{"icon":"bad icon","terminal_tab_title":"icon"}"#,
        ],
        &["project", "delete", "M1"],
        &["project", "sessions", "MUX", "bad:name"],
        &["profile", "add", r#"{"name":""}"#],
        &["profile", "add", r#"{"name":"Work","unknown":true}"#],
        &["profile", "get", "0"],
        &["profile", "edit", "1", r#"{"projects":["MUX"]}"#],
        &["profile", "edit", "1", r#"{"name":"Job"}"#],
        &[
            "profile",
            "edit",
            "1",
            r#"{"name":" ","name_observed":"Job"}"#,
        ],
        &["profile", "edit", "1", "{}"],
        &[
            "profile",
            "edit",
            "1",
            r#"{"projects":["MUX","mux"],"projects_observed":[]}"#,
        ],
        &[
            "profile",
            "appearance",
            "1",
            r##"{"appearance":{"icon":"terminal","color":"#f47700"}}"##,
        ],
        &[
            "profile",
            "layout",
            "1",
            r#"{"terminal_layout":{"terminal_layout_id":0},"terminal_layout_observed":{}}"#,
        ],
        &[
            "profile",
            "projects",
            "move",
            "1",
            r#"{"project_id":"MUX","position":0,"direction":"left","adjacent_project_id":"APP"}"#,
        ],
        &["profile", "tabs", "open", "1", "bad:name"],
    ])
}

#[test]
fn other_resource_mutations_reject_invalid_inputs_before_effects() -> TestResult {
    reject_invalid_mutations(&[
        &["settings", "shell-lifecycle", "invalid"],
        &["settings", "file-icon-theme", "invalid"],
        &["settings", "terminal-tab-title", "invalid"],
        &[
            "terminal",
            "action",
            "add",
            r#"{"definition":{"kind":"text","text":"ls","unknown":true}}"#,
        ],
        &[
            "terminal",
            "action",
            "add",
            r#"{"definition":{"kind":"built_in","action":"escape"}}"#,
        ],
        &[
            "terminal",
            "action",
            "edit",
            "1",
            r#"{"configuration":{"definition":{"kind":"text","text":"ls"}}}"#,
        ],
        &[
            "terminal",
            "action",
            "place",
            "1",
            r#"{"command_palette_menu_ids":[0],"terminal_keybar_ids":[]}"#,
        ],
        &["terminal", "layout", "edit", "1", r#"{"title":null}"#],
        &[
            "terminal",
            "keybar",
            "add",
            r#"{"title":"Work","actions":[1,1]}"#,
        ],
        &[
            "terminal",
            "menu",
            "add",
            r#"{"root_menu_id":1,"menus":[{"id":1,"label":"Work","icon":"terminal","entries":[{"menu_id":1}]}]}"#,
        ],
        &[
            "terminal",
            "controls",
            "edit",
            "1",
            r#"{"expected_revision":0,"changes":{"title":"Work"}}"#,
        ],
        &["terminal", "controls", "delete", "1"],
        &[
            "terminal",
            "controls",
            "appearance",
            r#"{"target":{"widget":"command_menu","action_id":1},"expected_revision":1,"opacity_behavior":"opaque"}"#,
        ],
        &[
            "push",
            "register",
            r#"{"endpoint":"https://push.example.test/cli","app_origin":"http://localhost","p256dh":[],"auth":[]}"#,
        ],
        &["push", "unregister", "bad"],
        &["devices", "pair", r#"{"credential":"bad","label":"CLI"}"#],
        &["devices", "passcode", "set", "bad"],
        &["devices", "passcode", "clear", "bad"],
        &[
            "devices",
            "passcode",
            "set",
            "0123456789abcdef0123456789abcdef",
        ],
        &["pair", "--passcode-stdin"],
        &["pair", "--passcode-stdin", "--origin", "not an origin"],
        &["file", "upload", "note.md", "--to", "relative"],
        &["project", "upload", "MUX", "-"],
        &["project", "upload", "MUX", "note.md", "--to", "relative"],
    ])
}

fn reject_invalid_mutations(cases: &[&[&str]]) -> TestResult {
    let fixture = CliFixture::new()?;
    let isolation = tempfile::tempdir()?;
    let config = isolation.path().join("invalid.toml");
    fs::write(&config, "invalid = [")?;
    let database = isolation.path().join("missing.db");
    for arguments in cases {
        let output = fixture
            .command()?
            .env("MIMUX_CONFIG", &config)
            .env("MIMUX_DATABASE_PATH", &database)
            .args(*arguments)
            .output()?;
        assert_eq!(
            output.status.code(),
            Some(2),
            "{arguments:?}: {}",
            stderr(&output)
        );
        assert_eq!(output.stdout, b"", "{arguments:?}");
        assert!(
            !stderr(&output).contains("host credential"),
            "{arguments:?}"
        );
        assert!(
            !stderr(&output).contains("reading configuration"),
            "{arguments:?}"
        );
    }
    assert!(!database.exists());
    assert_eq!(fixture.command_log(), "");
    Ok(())
}

#[test]
fn mutation_help_is_available_at_each_resource_without_effects() -> TestResult {
    let fixture = CliFixture::new()?;
    for resource in [
        vec!["project"],
        vec!["profile"],
        vec!["settings"],
        vec!["push"],
        vec!["file"],
        vec!["terminal", "action"],
        vec!["terminal", "layout"],
        vec!["terminal", "keybar"],
        vec!["terminal", "menu"],
        vec!["terminal", "controls"],
        vec!["profile", "projects"],
        vec!["profile", "tabs"],
    ] {
        let output = fixture.run(&[resource.as_slice(), &["--help"]].concat())?;
        assert!(output.status.success(), "{resource:?}: {}", stderr(&output));
        assert!(stdout(&output).contains("--port"));
        assert_eq!(output.stderr, b"");
    }
    assert_eq!(fixture.command_log(), "");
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
        ("quick_read_mode", serde_json::json!("invalid")),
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
        assert_eq!(output.stdout, Vec::<u8>::new());
        assert!(stderr(&output).contains("JSON_PAYLOAD"));
        assert!(!stderr(&output).contains("host credential"));
    }
    let missing = fixture.run(&["project", "add"])?;
    assert_eq!(missing.status.code(), Some(2));
    assert_eq!(missing.stdout, Vec::<u8>::new());
    assert_eq!(fixture.command_log(), "");
    assert!(!isolation.path().join("missing.db").exists());
    Ok(())
}

#[test]
fn a_command_whose_instance_has_no_socket_names_its_port() -> TestResult {
    let fixture = CliFixture::new()?;

    let output = fixture.run(&["--port", "7683", "project", "list", "--json"])?;

    assert_eq!(output.status.code(), Some(5), "{}", stderr(&output));
    assert_eq!(output.stdout, b"");
    assert!(
        stderr(&output).contains("no mimux server on port 7683"),
        "{}",
        stderr(&output)
    );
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
fn tailscale_status_lists_the_nodes_readable_tailscale_addresses() -> TestResult {
    for (reported, listed) in [
        (
            serde_json::json!(["100.64.0.5", "not an address"]),
            serde_json::json!(["100.64.0.5"]),
        ),
        (serde_json::Value::Null, serde_json::json!([])),
    ] {
        let fixture = CliFixture::new()?;
        fixture.write_serve_config(&enabled_config(7681, None))?;
        fixture.write_node_status(&serde_json::json!({
            "BackendState": "Running",
            "Self": {
                "Online": true,
                "DNSName": "box.example.ts.net.",
                "TailscaleIPs": reported,
                "CapMap": {"https": null}
            },
            "CurrentTailnet": {"MagicDNSEnabled": true},
            "CertDomains": ["box.example.ts.net"]
        }))?;

        let output = fixture.run(&["tailscale", "status", "--json"])?;

        assert!(output.status.success(), "stderr: {}", stderr(&output));
        let report: serde_json::Value = serde_json::from_slice(&output.stdout)?;
        assert_eq!(report["state"], "enabled");
        assert_eq!(report["addresses"], listed);
    }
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
    assert_eq!(output.stderr, Vec::<u8>::new());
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
        assert_ne!(report["reason"].as_str().unwrap(), "");
        assert_eq!(output.stderr, Vec::<u8>::new());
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
        assert_eq!(output.stderr, Vec::<u8>::new());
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
    assert_eq!(
        report["addresses"],
        serde_json::json!(["100.64.0.5", "fd7a:115c:a1e0::5"])
    );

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
    assert_eq!(conflict.stderr, Vec::<u8>::new());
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
fn tailscale_disable_reads_serve_before_the_node_and_refuses_only_a_public_mimux_handler()
-> TestResult {
    let stopped = CliFixture::new()?;
    stopped.write_node_status(&serde_json::json!({"BackendState": "Stopped"}))?;

    let unmapped = stopped.run(&["tailscale", "disable"])?;

    assert!(unmapped.status.success(), "stderr: {}", stderr(&unmapped));
    assert!(stdout(&unmapped).contains("already disabled"));
    assert!(
        !stopped
            .command_log()
            .lines()
            .any(|line| line == "status --json"),
        "{}",
        stopped.command_log()
    );

    let foreign = CliFixture::new()?;
    foreign.write_serve_config(
        r#"{"TCP":{"443":{"HTTPS":true}},"Web":{"box.example.ts.net:443":{"Handlers":{"/":{"Proxy":"http://127.0.0.1:9000"}}}},"AllowFunnel":{"box.example.ts.net:443":true}}"#,
    )?;

    let kept = foreign.run(&["tailscale", "disable"])?;

    assert_eq!(kept.status.code(), Some(4), "stderr: {}", stderr(&kept));
    assert!(
        stderr(&kept).contains("left it unchanged"),
        "{}",
        stderr(&kept)
    );

    let public = CliFixture::new()?;
    let mut serve: serde_json::Value = serde_json::from_str(&enabled_config(7681, None))?;
    serve["AllowFunnel"] = serde_json::json!({"box.example.ts.net:443": true});
    public.write_serve_config(&serve.to_string())?;

    let refused = public.run(&["tailscale", "disable"])?;

    assert_eq!(
        refused.status.code(),
        Some(4),
        "stderr: {}",
        stderr(&refused)
    );
    assert!(stderr(&refused).contains("Funnel"), "{}", stderr(&refused));
    assert!(!public.command_log().contains("set-path=/ off"));
    Ok(())
}

#[test]
fn tailscale_disable_names_serve_reset_for_a_mimux_handler_under_another_name() -> TestResult {
    let fixture = CliFixture::new()?;
    let mut serve: serde_json::Value = serde_json::from_str(&enabled_config(7681, None))?;
    let handler = serve["Web"]["box.example.ts.net:443"].take();
    serve["Web"] = serde_json::json!({"oldname.example.ts.net:443": handler});
    fixture.write_serve_config(&serve.to_string())?;

    let output = fixture.run(&["tailscale", "disable"])?;

    assert_eq!(output.status.code(), Some(4), "stderr: {}", stderr(&output));
    let reason = stderr(&output);
    assert!(reason.contains("oldname.example.ts.net:443"), "{reason}");
    assert!(reason.contains("tailscale serve reset"), "{reason}");
    assert!(!reason.contains("tailscale disable"), "{reason}");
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
    assert_eq!(fixture.command_log(), "");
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
    assert_eq!(output.stderr, Vec::<u8>::new());
    Ok(())
}

#[test]
fn agents_quiet_fails_while_no_server_answers() -> TestResult {
    let fixture = CliFixture::new()?;
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    drop(listener);

    let output = fixture.run(&[
        "--port",
        &port.to_string(),
        "agents",
        "quiet",
        "--minutes",
        "60",
    ])?;

    assert_eq!(output.status.code(), Some(5), "stderr: {}", stderr(&output));
    assert_eq!(output.stdout, Vec::<u8>::new());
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
fn demo_runs_the_sibling_server_on_the_port_its_command_line_names_alone() -> TestResult {
    let fixture = CliFixture::new()?;
    let installed = CliBesideServer::new()?;

    for arguments in [&["--port", "7777", "demo"][..], &["demo"][..]] {
        let output = fixture
            .command_of(&installed.cli())?
            .env("MIMUX_PORT", "7000")
            .args(arguments)
            .output()?;
        assert!(output.status.success(), "stderr: {}", stderr(&output));
    }

    assert_eq!(fixture.command_log(), "demo --port 7777\ndemo\n");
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
        &["lan", "enable"][..],
        &["pair", "--via", "lan"][..],
        &["pair", "--origin", "http://192.0.2.1:7682"][..],
        &[
            "devices",
            "pair",
            r#"{"credential":"123456","label":"CLI"}"#,
            "--origin",
            "http://192.0.2.1:7682",
        ][..],
        &["pair", "--via", "internet"][..],
        &["devices", "revoke"][..],
    ] {
        let output = fixture.run(args)?;
        assert_eq!(output.status.code(), Some(2));
        assert_eq!(output.stdout, Vec::<u8>::new());
    }
    assert_eq!(fixture.command_log(), "");
    for args in [
        &["connect", "--help"][..],
        &["pair", "--help"][..],
        &["devices", "--help"][..],
    ] {
        assert!(fixture.run(args)?.status.success());
    }
    Ok(())
}
