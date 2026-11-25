//! Profile API commands: membership, settings, and tabs, and the stream connections tab snapshots
//! release.

use super::*;

#[test]
fn repeated_profile_tab_snapshots_release_stream_connections() -> TestResult {
    let fixture = Fixture::new()?;
    let server = fixture.start_server()?;
    let profile =
        result_id(&fixture.api_json(server.port, &["profile", "ensure-active", "--json"])?)?;
    for _ in 0..80 {
        let tabs = fixture.api_json(server.port, &["profile", "tabs", "list", &profile])?;
        assert_eq!(tabs["id"].as_i64(), profile.parse::<i64>().ok());
        assert_eq!(tabs["tabs"], serde_json::json!([]));
    }
    Ok(())
}

#[test]
fn profile_api_commands_persist_membership_settings_and_tabs() -> TestResult {
    use serde_json::json;

    let fixture = Fixture::new()?;
    let server = fixture.start_server()?;
    let port = server.port;
    let initial = fixture.api_json(port, &["profile", "ensure-active", "--json"])?;
    let work =
        result_id(&fixture.api_json(port, &["profile", "add", r#"{"name":"Work"}"#, "--json"])?)?;
    for (id, session) in [("MUX", "mimux"), ("APP", "application")] {
        let directory = fixture.directory.path().join(id);
        fs::create_dir_all(&directory)?;
        let payload = json!({"id": id, "display_name": id, "directory": directory, "mux_session_name": session, "quick_read_mode": "include", "viewable_extensions": ["MD"]}).to_string();
        fixture.api_success(port, &["project", "add", &payload])?;
    }
    fixture.api_success(port, &["profile", "projects", "add", &work, "MUX", "APP"])?;
    fixture.api_success(
        port,
        &[
            "profile",
            "projects",
            "move",
            &work,
            r#"{"project_id":"APP","position":1,"direction":"up","adjacent_project_id":"MUX"}"#,
        ],
    )?;
    let profile = fixture.api_json(port, &["profile", "get", &work])?;
    assert_eq!(profile["projects"], json!(["APP", "MUX"]));
    let edit = r#"{"projects":["MUX"],"projects_observed":["APP","MUX"]}"#;
    fixture.api_success(port, &["profile", "edit", &work, edit])?;
    fixture.api_success(port, &["profile", "edit", &work, edit])?;
    fixture.api_failure(
        port,
        &[
            "profile",
            "edit",
            &work,
            r#"{"projects":["APP"],"projects_observed":["APP","MUX"]}"#,
        ],
        4,
    )?;
    fixture.api_success(port, &["profile", "projects", "remove", &work, "MUX"])?;
    fixture.api_success(port, &["profile", "projects", "add", &work, "MUX", "APP"])?;
    fixture.api_success(port, &["profile", "file-filter", &work, "all_files"])?;
    fixture.api_success(port, &["profile", "activate", &work])?;
    assert_eq!(
        result_id(&fixture.api_json(port, &["profile", "active"])?)?,
        work
    );
    assert_eq!(
        result_id(&fixture.api_json(port, &["profile", "ensure-active", "--json"])?)?,
        work
    );
    let appearance = json!({"appearance": {"icon": "heart", "color": "#628ee8"}, "appearance_observed": profile["appearance"]}).to_string();
    fixture.api_success(port, &["profile", "appearance", &work, &appearance])?;
    fixture.api_success(port, &["profile", "appearance", &work, &appearance])?;
    let stale = json!({"appearance": {"icon": "terminal", "color": "#ef72a8"}, "appearance_observed": profile["appearance"]}).to_string();
    fixture.api_failure(port, &["profile", "appearance", &work, &stale], 4)?;
    fixture.api_success(port, &["profile", "layout", &work, r#"{"terminal_layout":{"terminal_layout_id":1},"terminal_layout_observed":{"terminal_layout_id":null}}"#])?;
    fixture.api_success(port, &["profile", "layout", &work, r#"{"terminal_layout":{"terminal_layout_id":null},"terminal_layout_observed":{"terminal_layout_id":1}}"#])?;
    fixture.api_success(port, &["profile", "tabs", "open", &work, "mimux"])?;
    let tabs = fixture.api_json(port, &["profile", "tabs", "list", &work])?;
    assert_eq!(
        tabs["tabs"],
        json!([{"project_id": "MUX", "session_name": "mimux"}])
    );
    fixture.api_success(port, &["profile", "tabs", "close", &work, "mimux"])?;
    assert_eq!(
        fixture.api_json(port, &["profile", "tabs", "list", &work])?["tabs"],
        json!([])
    );
    let stored = fixture.api_json(port, &["profile", "get", &work])?;
    assert_eq!(stored["file_filter"], "all_files");
    assert_eq!(
        stored["appearance"],
        json!({"icon": "heart", "color": "#628ee8"})
    );
    assert_eq!(stored["terminal_layout_id"], serde_json::Value::Null);
    drop(server);
    let restarted = fixture.start_server()?;
    assert_eq!(
        fixture.api_json(restarted.port, &["profile", "get", &work])?,
        stored
    );
    fixture.api_success(restarted.port, &["project", "delete", "MUX"])?;
    fixture.api_failure(restarted.port, &["project", "get", "MUX"], 6)?;
    assert_eq!(
        fixture.api_json(restarted.port, &["profile", "get", &work])?["projects"],
        json!(["APP"])
    );
    fixture.api_success(
        restarted.port,
        &["profile", "activate", &result_id(&initial)?],
    )?;
    fixture.api_success(restarted.port, &["profile", "delete", &work])?;
    fixture.api_failure(restarted.port, &["profile", "get", &work], 6)?;
    assert!(!fixture.systemctl_log.exists());
    Ok(())
}

#[test]
fn profile_edit_renames_a_profile_whose_name_was_observed() -> TestResult {
    let fixture = Fixture::new()?;
    let server = fixture.start_server()?;
    let port = server.port;
    let work =
        result_id(&fixture.api_json(port, &["profile", "add", r#"{"name":"Work"}"#, "--json"])?)?;
    let rename = r#"{"name":"Job","name_observed":"Work"}"#;
    fixture.api_success(port, &["profile", "edit", &work, rename])?;
    fixture.api_success(port, &["profile", "edit", &work, rename])?;
    fixture.api_failure(
        port,
        &[
            "profile",
            "edit",
            &work,
            r#"{"name":"Office","name_observed":"Work"}"#,
        ],
        4,
    )?;
    assert_eq!(
        fixture.api_json(port, &["profile", "get", &work])?["name"],
        "Job"
    );
    Ok(())
}
