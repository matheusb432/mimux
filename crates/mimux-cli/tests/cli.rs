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
        "terminal",
        "profile",
        "settings",
        "push",
        "file",
    ] {
        assert!(help.contains(command), "missing command {command}: {help}");
    }
    assert!(!help.contains("doctor"));
    assert_eq!(
        help.contains("ghostty"),
        cfg!(feature = "ghostty"),
        "{help}"
    );
    Ok(())
}

#[test]
#[cfg(feature = "ghostty")]
fn ghostty_help_scopes_launch_options_to_open() -> TestResult {
    let fixture = CliFixture::new()?;
    let output = fixture.run(&["ghostty", "--help"])?;
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(stdout(&output).contains("open"));
    assert!(!stdout(&output).contains("companion"));
    assert!(!stdout(&output).contains("remote-attach"));
    let output = fixture.run(&["ghostty", "open", "--help"])?;
    assert!(output.status.success(), "{}", stderr(&output));
    for expected in ["--profile", "--binary", "--port", "MIMUX_GHOSTTY_BINARY"] {
        assert!(stdout(&output).contains(expected), "{}", stdout(&output));
    }
    let output = fixture.run(&["ghostty", "stop", "--help"])?;
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(stdout(&output).contains("--port"));
    assert!(stdout(&output).contains("preserving saved tabs"));
    assert_eq!(output.stderr, Vec::<u8>::new());
    for arguments in [
        &["ghostty"][..],
        &["ghostty", "--profile", "work", "open"],
        &["ghostty", "stop", "--profile", "work"],
    ] {
        let output = fixture.run(arguments)?;
        assert_eq!(output.status.code(), Some(2), "{arguments:?}");
        assert_eq!(output.stdout, Vec::<u8>::new(), "{arguments:?}");
    }
    assert_eq!(fixture.command_log(), "");
    Ok(())
}

#[cfg(feature = "ghostty")]
fn ghostty_command(
    fixture: &CliFixture,
    root: &std::path::Path,
) -> TestResult<std::process::Command> {
    fs::create_dir_all(root.join("config"))?;
    let mut command = fixture.command()?;
    command
        .current_dir(root)
        .env("MIMUX_CONFIG", root.join("config/config.toml"))
        .env("MIMUX_DATABASE_PATH", root.join("state.db"))
        .env("XDG_CONFIG_HOME", root.join("config"))
        .env("XDG_DATA_HOME", root.join("data"))
        .env("XDG_CACHE_HOME", root.join("cache"))
        .env(
            "DBUS_SESSION_BUS_ADDRESS",
            format!("unix:path={}/no-bus", root.display()),
        )
        .env_remove("MIMUX_GHOSTTY_BINARY");
    Ok(command)
}

#[test]
#[cfg(feature = "ghostty")]
fn ghostty_settings_rejects_redirected_streams_before_terminal_effects() -> TestResult {
    let fixture = CliFixture::new()?;
    let root = tempfile::tempdir()?;
    fixture.write_executable(
        "fc-list",
        "#!/bin/sh\nprintf 'fc-list\\n' >> \"$MIMUX_TEST_LOG\"\nprintf 'monospace\\n'\n",
    )?;
    let output = ghostty_command(&fixture, root.path())?
        .args(["ghostty", "settings"])
        .stdin(std::process::Stdio::null())
        .output()?;

    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    assert!(stderr(&output).contains("requires an interactive terminal"));
    assert_eq!(output.stdout, b"");
    assert!(!output.stderr.contains(&0x1b));
    assert_eq!(fixture.command_log(), "");
    assert!(!root.path().join("state.db").exists());
    assert!(!root.path().join("config/ghostty").exists());
    Ok(())
}

#[test]
#[cfg(feature = "ghostty")]
fn ghostty_binary_precedence_and_missing_binary_guidance_work_outside_the_repository() -> TestResult
{
    let fixture = CliFixture::new()?;
    let root = tempfile::tempdir()?;
    for (flag, environment, configured, expected) in [
        (
            Some("flag-ghostty"),
            Some("environment-ghostty"),
            true,
            std::path::PathBuf::from("flag-ghostty"),
        ),
        (
            None,
            Some("environment-ghostty"),
            true,
            std::path::PathBuf::from("environment-ghostty"),
        ),
        (
            None,
            None,
            true,
            root.path().join("config/renderer/bin/ghostty"),
        ),
        (
            None,
            None,
            false,
            root.path().join("data/mimux/ghostty/bin/ghostty"),
        ),
    ] {
        let mut command = ghostty_command(&fixture, root.path())?;
        let config = root.path().join("config/config.toml");
        fs::write(
            &config,
            if configured {
                "[ghostty]\nbinary = 'renderer/bin/ghostty'\n"
            } else {
                ""
            },
        )?;
        command.args(["ghostty", "open"]);
        if let Some(flag) = flag {
            command.args(["--binary", flag]);
        }
        if let Some(environment) = environment {
            command.env("MIMUX_GHOSTTY_BINARY", environment);
        }
        let output = command.output()?;
        let diagnostic = stderr(&output);
        assert_eq!(output.status.code(), Some(5), "{diagnostic}");
        assert_eq!(output.stdout, b"");
        assert!(
            diagnostic.contains(&format!("missing at `{}`", expected.display())),
            "{diagnostic}"
        );
        assert!(diagnostic.contains("mimux ghostty setup"), "{diagnostic}");
        assert!(diagnostic.contains("ghostty.binary"), "{diagnostic}");
        assert!(
            diagnostic.contains(&config.display().to_string()),
            "{diagnostic}"
        );
        assert!(!diagnostic.contains("just "), "{diagnostic}");
        assert!(!root.path().join("state.db").exists());
        assert!(!root.path().join("config/ghostty").exists());
    }
    Ok(())
}

#[test]
#[cfg(feature = "ghostty")]
fn ghostty_setup_rejects_conflicting_or_missing_imports_before_installing() -> TestResult {
    let fixture = CliFixture::new()?;
    let root = tempfile::tempdir()?;
    for arguments in [
        &["--no-import", "--reimport"][..],
        &["--no-import", "--import-from", "ghostty-config"],
        &["--import-from", "missing"],
        &["--reimport"],
    ] {
        let output = ghostty_command(&fixture, root.path())?
            .args([
                "ghostty",
                "setup",
                "--directory",
                "bundle",
                "--cache-dir",
                "cache",
            ])
            .args(arguments)
            .output()?;
        assert_eq!(
            output.status.code(),
            Some(2),
            "{arguments:?}: {}",
            stderr(&output)
        );
        assert_eq!(output.stdout, b"");
        for created in ["bundle", "cache", "config/ghostty", "config/config.toml"] {
            assert!(
                !root.path().join(created).exists(),
                "{arguments:?}: {created}"
            );
        }
    }
    Ok(())
}

#[test]
#[cfg(feature = "ghostty")]
fn ghostty_rejects_invalid_path_configuration_before_desktop_effects() -> TestResult {
    let fixture = CliFixture::new()?;
    let root = tempfile::tempdir()?;
    for contents in [
        "ghostty = 'invalid'",
        "[ghostty]\nbinary = 42",
        "[ghostty]\nbinary = ''",
    ] {
        let mut command = ghostty_command(&fixture, root.path())?;
        let config = root.path().join("config/config.toml");
        fs::write(&config, contents)?;
        let output = command.args(["ghostty", "open"]).output()?;
        assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
        assert!(stderr(&output).contains("ghostty.binary"));
        assert_eq!(output.stdout, b"");
        assert_eq!(fs::read_to_string(config)?, contents);
        assert!(!root.path().join("state.db").exists());
    }
    fs::write(root.path().join("config/config.toml"), "")?;
    let output = ghostty_command(&fixture, root.path())?
        .env("MIMUX_GHOSTTY_BINARY", "")
        .args(["ghostty", "open"])
        .output()?;
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr(&output).contains("MIMUX_GHOSTTY_BINARY must name"));
    Ok(())
}

#[test]
#[cfg(feature = "ghostty")]
fn ghostty_rejects_invalid_hosts_before_desktop_effects() -> TestResult {
    let fixture = CliFixture::new()?;
    let root = tempfile::tempdir()?;
    for contents in [
        "[remote]\nhosts = 'notebook'",
        "[remote]\nhosts = ['-oProxyCommand=sh']",
        "[remote]\nhosts = ['notebook', 'notebook']",
    ] {
        let mut command = ghostty_command(&fixture, root.path())?;
        fs::write(root.path().join("config/config.toml"), contents)?;
        let output = command
            .args(["ghostty", "open", "--binary", "/missing/ghostty"])
            .output()?;
        assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
        assert!(
            stderr(&output).contains("remote.hosts"),
            "{}",
            stderr(&output)
        );
        assert!(!root.path().join("config/ghostty").exists());
    }
    Ok(())
}

#[test]
#[cfg(feature = "ghostty")]
fn ghostty_remote_attach_reattaches_until_tmux_exits_successfully() -> TestResult {
    let fixture = CliFixture::new()?;
    let root = tempfile::tempdir()?;
    let calls = root.path().join("ssh-calls");
    fixture.write_executable(
        "ssh",
        &format!(
            "#!/bin/sh\nprintf '%s|' \"$@\" >> '{calls}'\necho >> '{calls}'\n\
             attempt=$(wc -l < '{calls}')\n\
             case $attempt in 1) exit 255 ;; 2) echo \"can't find session\" >&2; exit 1 ;; esac\n",
            calls = calls.display()
        ),
    )?;
    let mut child = ghostty_command(&fixture, root.path())?
        .args(["ghostty", "remote-attach", "notebook", "alpha-2"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()?;
    // Each line skips one retry delay.
    std::io::Write::write_all(&mut child.stdin.take().ok_or("stdin")?, b"\n\n")?;
    let output = child.wait_with_output()?;
    assert!(output.status.success(), "{}", stderr(&output));
    let attempt = "-t|-o|ControlPath=none|-o|ConnectTimeout=10|-o|ServerAliveInterval=15|-o|ServerAliveCountMax=3|--|\
                   notebook|'tmux' 'attach-session' '-t' '=alpha-2'|";
    assert_eq!(
        fs::read_to_string(&calls)?,
        format!("{attempt}\n").repeat(3)
    );
    let shown = stdout(&output);
    assert!(shown.contains("Disconnected from notebook."), "{shown}");
    assert!(
        shown.contains("tmux on notebook could not attach alpha-2 (exit status: 1)."),
        "{shown}"
    );

    let output = ghostty_command(&fixture, root.path())?
        .args([
            "ghostty",
            "remote-attach",
            "--",
            "-oProxyCommand=sh",
            "alpha",
        ])
        .output()?;
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    assert_eq!(fs::read_to_string(&calls)?.lines().count(), 3);
    Ok(())
}

#[test]
#[cfg(feature = "ghostty")]
fn ghostty_setup_help_and_failure_preserve_configuration_without_a_running_server() -> TestResult {
    let fixture = CliFixture::new()?;
    let root = tempfile::tempdir()?;
    let output = ghostty_command(&fixture, root.path())?
        .args(["ghostty", "setup", "--help"])
        .output()?;
    assert!(output.status.success(), "{}", stderr(&output));
    for expected in ["--directory", "--cache-dir", "Docker", "config.toml"] {
        assert!(stdout(&output).contains(expected), "{}", stdout(&output));
    }
    assert_eq!(output.stderr, b"");
    assert!(!root.path().join("config/config.toml").exists());
    let config = root.path().join("config/config.toml");
    let contents =
        "# Keep these settings\n[server]\nport = 9123\n[ghostty]\nbinary = '/previous/ghostty'\n";
    fs::write(&config, contents)?;
    fixture.write_executable(
        "docker",
        "#!/bin/sh\nprintf 'Docker unavailable\\n' >&2\nexit 1\n",
    )?;
    let output = ghostty_command(&fixture, root.path())?
        .args(["ghostty", "setup"])
        .output()?;
    assert_eq!(output.status.code(), Some(5), "{}", stderr(&output));
    assert!(
        stderr(&output).contains("checking Docker"),
        "{}",
        stderr(&output)
    );
    assert_eq!(output.stdout, b"");
    assert_eq!(fs::read_to_string(config)?, contents);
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
        &["file", "upload", "note.md", "--to", "relative"],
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
        assert_eq!(output.stdout, Vec::<u8>::new());
    }
    assert_eq!(fixture.command_log(), "");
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
