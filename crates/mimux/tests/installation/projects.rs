//! Project commands and project API edits through the authenticated catalog.

use super::*;

#[test]
fn project_commands_drive_the_authenticated_catalog_and_state_changes() -> TestResult {
    let fixture = Fixture::new()?;
    let directory = fixture.directory.path().join("project");
    fs::create_dir_all(&directory)?;
    let server = fixture.start_server()?;

    let payload = serde_json::json!({
        "id": " mux ",
        "display_name": " Mimux ",
        "directory": directory,
        "mux_session_name": "mimux",
    })
    .to_string();
    let added = fixture.project_command(server.port, &["add", &payload])?;
    assert!(added.status.success(), "{}", stderr(&added));
    assert_eq!(String::from_utf8(added.stdout)?, "Added project: MUX\n");
    assert_eq!(added.stderr, b"");
    assert!(!fixture.systemctl_log.exists());

    let duplicate = fixture.project_command(server.port, &["add", &payload, "--json"])?;
    assert_eq!(duplicate.status.code(), Some(4), "{}", stderr(&duplicate));
    assert_eq!(duplicate.stdout, b"");
    assert_ne!(duplicate.stderr, b"");

    let missing = fixture.project_command(server.port, &["get", "ZZZ"])?;
    assert_eq!(missing.status.code(), Some(6), "{}", stderr(&missing));
    assert_eq!(missing.stdout, b"");

    let listed = fixture.project_command(server.port, &["list"])?;
    assert!(listed.status.success(), "{}", stderr(&listed));
    assert_eq!(String::from_utf8(listed.stdout)?, "MUX :: Mimux (active)\n");

    let got = fixture.project_command(server.port, &["get", "MUX"])?;
    assert!(got.status.success(), "{}", stderr(&got));
    let project: serde_json::Value = serde_json::from_slice(&got.stdout)?;
    assert_eq!(project["id"], "MUX");
    assert_eq!(project["status"], "active");
    assert_eq!(project["directory"], directory.to_string_lossy().as_ref());
    assert_eq!(project["display_name"], "Mimux");
    assert_eq!(project["mux_session_name"], "mimux");
    assert_eq!(project["color"], serde_json::Value::Null);
    assert_eq!(project["viewable_extensions"], serde_json::json!(["md"]));
    assert_eq!(project["file_ignore_mode"], "gitignore");
    assert_eq!(
        project["upload_directory"],
        serde_json::json!({"kind": "relative", "path": ".mimux/uploaded"})
    );
    assert_eq!(project["push_notifications"], "follows_device");
    assert_eq!(
        project["terminal_layout"]["terminal_layout_id"],
        serde_json::Value::Null
    );

    let paused = fixture.project_command(server.port, &["pause", "MUX", "--json"])?;
    assert!(paused.status.success(), "{}", stderr(&paused));
    let state: serde_json::Value = serde_json::from_slice(&paused.stdout)?;
    assert_eq!(
        state,
        serde_json::json!([{"id": "MUX", "outcome": "changed"}])
    );
    let listed = fixture.project_command(server.port, &["list", "--json"])?;
    assert!(listed.status.success(), "{}", stderr(&listed));
    let projects: serde_json::Value = serde_json::from_slice(&listed.stdout)?;
    assert_eq!(projects[0]["status"], "paused");
    assert_eq!(projects[0]["paused_by"], "id");

    let repeated = fixture.project_command(server.port, &["pause", "MUX"])?;
    assert!(repeated.status.success(), "{}", stderr(&repeated));
    assert_eq!(
        String::from_utf8(repeated.stdout)?,
        "Kept MUX: already paused\nPaused 0 projects, 1 unchanged\n"
    );
    let held = fixture.project_command(server.port, &["resume", "--kind", "personal"])?;
    assert!(held.status.success(), "{}", stderr(&held));
    assert!(String::from_utf8(held.stdout)?.ends_with("Resumed 0 projects, 0 unchanged, 1 held\n"));
    let neither = fixture.project_command(server.port, &["resume"])?;
    assert_eq!(neither.status.code(), Some(2), "{}", stderr(&neither));

    let resumed = fixture.project_command(server.port, &["resume", "MUX"])?;
    assert!(resumed.status.success(), "{}", stderr(&resumed));
    assert_eq!(
        String::from_utf8(resumed.stdout)?,
        "Resumed MUX\nResumed 1 project, 0 unchanged\n"
    );
    Ok(())
}

#[test]
fn project_catalogue_commands_set_groups_management_and_print_fields() -> TestResult {
    let fixture = Fixture::new()?;
    let directory = fixture.directory.path().join("project");
    fs::create_dir_all(&directory)?;
    let server = fixture.start_server()?;
    let payload = serde_json::json!({
        "id": "MUX",
        "display_name": "Mimux",
        "directory": directory,
        "mux_session_name": "mimux",
        "git_remote": "git@example.com:me/mimux.git",
        "affiliation": "work",
        "groups": ["rust", "apps", "rust"],
        "include_in_full_export": false,
        "build_delivery": "off",
    })
    .to_string();
    let added = fixture.project_command(server.port, &["add", &payload])?;
    assert!(added.status.success(), "{}", stderr(&added));
    let field = |name: &str| -> Result<String, Box<dyn std::error::Error>> {
        let output = fixture.project_command(server.port, &["get", "MUX", "--field", name])?;
        assert!(output.status.success(), "{}", stderr(&output));
        Ok(String::from_utf8(output.stdout)?)
    };
    assert_eq!(field("git-remote")?, "git@example.com:me/mimux.git\n");
    assert_eq!(field("affiliation")?, "work\n");
    assert_eq!(field("mux-session-name")?, "mimux\n");

    let got = fixture.project_command(server.port, &["get", "MUX"])?;
    let project: serde_json::Value = serde_json::from_slice(&got.stdout)?;
    assert_eq!(project["groups"], serde_json::json!(["apps", "rust"]));
    assert_eq!(project["include_in_full_export"], false);
    assert_eq!(project["build_delivery"], "off");
    assert_eq!(project["paused_by"], serde_json::Value::Null);

    let grouped = fixture.project_command(server.port, &["groups", "MUX", "games"])?;
    assert!(grouped.status.success(), "{}", stderr(&grouped));
    let edited = fixture.project_command(
        server.port,
        &[
            "edit",
            "MUX",
            r#"{"git_remote":null,"affiliation":"personal","build_delivery":"on"}"#,
        ],
    )?;
    assert!(edited.status.success(), "{}", stderr(&edited));
    let got = fixture.project_command(server.port, &["get", "MUX"])?;
    let project: serde_json::Value = serde_json::from_slice(&got.stdout)?;
    assert_eq!(project["groups"], serde_json::json!(["games"]));
    assert_eq!(project["git_remote"], serde_json::Value::Null);
    assert_eq!(project["affiliation"], "personal");
    assert_eq!(project["build_delivery"], "on");

    let listed = fixture.project_command(server.port, &["ls"])?;
    assert!(listed.status.success(), "{}", stderr(&listed));
    assert_eq!(
        String::from_utf8(listed.stdout)?,
        format!("{}\tMUX\tMimux\n", directory.display())
    );
    let unmanaged = fixture.project_command(server.port, &["unmanage", "MUX", "--json"])?;
    assert!(unmanaged.status.success(), "{}", stderr(&unmanaged));
    let state: serde_json::Value = serde_json::from_slice(&unmanaged.stdout)?;
    assert_eq!(
        state,
        serde_json::json!([{"id": "MUX", "outcome": "changed"}])
    );
    assert_eq!(field("status")?, "unmanaged\n");
    let listed = fixture.project_command(server.port, &["ls"])?;
    assert_eq!(listed.stdout, b"");
    let managed = fixture.project_command(server.port, &["manage", "MUX"])?;
    assert!(managed.status.success(), "{}", stderr(&managed));
    assert_eq!(field("status")?, "active\n");
    Ok(())
}

#[test]
fn project_add_sends_optional_settings_and_reports_rpc_failures() -> TestResult {
    let fixture = Fixture::new()?;
    let directory = fixture.directory.path().join("project");
    fs::create_dir_all(&directory)?;
    let server = fixture.start_server()?;
    let uploads = fixture.directory.path().join("uploads");
    let payload = serde_json::json!({
        "id": "TEST",
        "display_name": "Custom project",
        "directory": directory,
        "mux_session_name": "custom",
        "color": "#A0DD72",
        "viewable_extensions": ["RS", ".md", "rs"],
        "quick_read_mode": "exclude",
        "file_ignore_mode": "show_all",
        "upload_directory": {"kind": "absolute", "path": uploads},
        "push_notifications": "disabled",
        "terminal_layout": {"terminal_layout_id": 1},
    });
    let mut missing_profile = payload.clone();
    missing_profile["profile_id"] = serde_json::json!(999);
    let rejected = fixture.project_command(server.port, &["add", &missing_profile.to_string()])?;
    assert_eq!(rejected.status.code(), Some(6), "{}", stderr(&rejected));
    assert_eq!(rejected.stdout, b"");
    assert_ne!(rejected.stderr, b"");

    let added = fixture.project_command(server.port, &["add", &payload.to_string(), "--json"])?;
    assert!(added.status.success(), "{}", stderr(&added));
    assert_eq!(added.stderr, b"");
    let state: serde_json::Value = serde_json::from_slice(&added.stdout)?;
    assert_eq!(state, serde_json::json!({"id": "TEST", "status": "active"}));

    let got = fixture.project_command(server.port, &["get", "TEST"])?;
    assert!(got.status.success(), "{}", stderr(&got));
    let project: serde_json::Value = serde_json::from_slice(&got.stdout)?;
    assert_eq!(project["display_name"], "Custom project");
    assert_eq!(project["mux_session_name"], "custom");
    assert_eq!(project["color"], "#a0dd72");
    assert_eq!(
        project["viewable_extensions"],
        serde_json::json!(["rs", "md"])
    );
    assert_eq!(project["file_ignore_mode"], "show_all");
    assert_eq!(project["quick_read_mode"], "exclude");
    assert_eq!(
        project["upload_directory"],
        serde_json::json!({"kind": "absolute", "path": uploads})
    );
    assert_eq!(project["push_notifications"], "disabled");
    assert_eq!(project["terminal_layout"]["terminal_layout_id"], 1);
    assert!(!fixture.systemctl_log.exists());
    Ok(())
}

#[test]
fn project_api_edits_persist_settings_and_require_rename_acknowledgements() -> TestResult {
    use serde_json::json;

    let fixture = Fixture::new()?;
    let server = fixture.start_server()?;
    let port = server.port;
    let directory = fixture.directory.path().join("project");
    fs::create_dir_all(&directory)?;
    let payload = json!({"id": "MUX", "display_name": "Mimux", "directory": directory, "mux_session_name": "mimux"}).to_string();
    fixture.api_success(port, &["project", "add", &payload])?;
    fixture.api_success(port, &["project", "edit", "MUX", r##"{"display_name":"Mimux","color":"#f47700","quick_read_mode":"exclude","viewable_extensions":[],"file_ignore_mode":"show_all","push_notifications":"disabled","terminal_layout":{"terminal_layout_id":1},"upload_directory":{"kind":"relative","path":"uploads"}}"##])?;
    fixture.api_success(port, &["project", "appearance", "MUX", r##"{"icon":"heart","color_override":"#628ee8","terminal_tab_title":"icon_project_name"}"##])?;
    let project = fixture.api_json(port, &["project", "get", "MUX"])?;
    assert_eq!(project["quick_read_mode"], "exclude");
    assert_eq!(project["viewable_extensions"], json!([]));
    assert_eq!(project["color"], "#f47700");
    assert_eq!(project["appearance"]["color_override"], "#628ee8");
    assert_eq!(
        project["appearance"]["terminal_tab_title"],
        "icon_project_name"
    );
    assert_eq!(project["terminal_layout"]["terminal_layout_id"], 1);
    fixture.api_success(
        port,
        &[
            "project",
            "edit",
            "MUX",
            r#"{"color":null,"terminal_layout":{"terminal_layout_id":null}}"#,
        ],
    )?;
    fixture.api_success(
        port,
        &[
            "project",
            "appearance",
            "MUX",
            r#"{"icon":"terminal","color_override":null,"terminal_tab_title":"session_name"}"#,
        ],
    )?;
    let rejected = fixture.api_failure(
        port,
        &[
            "project",
            "edit",
            "MUX",
            r#"{"mux_session_name":"mimux-next"}"#,
        ],
        4,
    )?;
    assert!(stderr(&rejected).contains("--acknowledge: mux_session_renamed"));
    assert_eq!(
        fixture.api_json(port, &["project", "get", "MUX"])?["mux_session_name"],
        "mimux"
    );
    fixture.api_success(
        port,
        &[
            "project",
            "edit",
            "MUX",
            r#"{"mux_session_name":"mimux-next"}"#,
            "--acknowledge",
            "mux_session_renamed",
        ],
    )?;
    drop(server);
    let restarted = fixture.start_server()?;
    let project = fixture.api_json(restarted.port, &["project", "get", "MUX"])?;
    assert_eq!(project["mux_session_name"], "mimux-next");
    assert_eq!(project["color"], serde_json::Value::Null);
    assert_eq!(
        project["terminal_layout"]["terminal_layout_id"],
        serde_json::Value::Null
    );
    assert_eq!(
        project["appearance"]["color_override"],
        serde_json::Value::Null
    );
    assert!(!fixture.systemctl_log.exists());
    Ok(())
}
