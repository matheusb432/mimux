#![cfg(test)]

//! Drives `GET /projects` through the real process with a stub loom executable.

use std::{
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Child, Command},
};

mod support;

/// Writes a stub `loom` executable that answers the JSON project-list command.
fn stub_loom_with_projects() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    let script = dir.path().join("loom");
    std::fs::write(
        &script,
        r##"#!/bin/sh
[ "$*" = "project list --json" ] || exit 1
printf '%s' '[{"id":"ZED","title":"zed-config","mux_session_name":"zed-work","source":{"kind":"directory","value":"/h/projects/zed-cfg"},"is_paused":false,"color":"#123456"},{"id":"LOM","title":"loom","mux_session_name":"loom-tools","source":{"kind":"directory","value":"/h/projects/loom"},"is_paused":false,"color":null}]'
"##,
    )
    .expect("write stub loom");
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
        .expect("chmod stub loom");
    dir
}

fn stub_loom_without_projects() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    let script = dir.path().join("loom");
    std::fs::write(
        &script,
        "#!/bin/sh\n[ \"$*\" = \"project list --json\" ] || exit 1\nprintf '[]'\n",
    )
    .expect("write stub loom");
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
        .expect("chmod stub loom");
    dir
}

fn stub_failing_loom() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    let script = dir.path().join("loom");
    std::fs::write(&script, "#!/bin/sh\nexit 7\n").expect("write stub loom");
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
        .expect("chmod stub loom");
    dir
}

fn spawn_server(port: u16, cwd: &Path, loom: &str) -> Child {
    Command::new(env!("CARGO_BIN_EXE_mimux-server"))
        .args([
            "--port",
            &port.to_string(),
            "--interface",
            "127.0.0.1",
            "--loom",
            loom,
        ])
        .env("XDG_DATA_HOME", cwd.join("xdg-data"))
        .current_dir(cwd)
        .spawn()
        .expect("spawn mimux-server")
}

#[test]
fn get_projects_returns_tracked_projects_sorted_by_id() {
    let loom_dir = stub_loom_with_projects();
    let cwd = tempfile::tempdir().expect("tempdir");
    let server = support::spawn_on_free_port(|port| {
        spawn_server(
            port,
            cwd.path(),
            loom_dir.path().join("loom").to_str().unwrap(),
        )
    });

    let response =
        reqwest::blocking::get(format!("http://127.0.0.1:{}/projects", server.port())).unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK);
    assert_eq!(
        response.json::<Vec<mimux_wire::ProjectDto>>().unwrap(),
        vec![
            mimux_wire::ProjectDto {
                id: "LOM".into(),
                title: "loom".into(),
                mux_session_name: "loom-tools".into(),
                path: "/h/projects/loom".into(),
                color: "#f47700".into(),
            },
            mimux_wire::ProjectDto {
                id: "ZED".into(),
                title: "zed-config".into(),
                mux_session_name: "zed-work".into(),
                path: "/h/projects/zed-cfg".into(),
                color: "#123456".into(),
            },
        ]
    );
}

#[test]
fn get_projects_returns_empty_list_when_loom_outputs_nothing() {
    let loom_dir = stub_loom_without_projects();
    let cwd = tempfile::tempdir().expect("tempdir");
    let server = support::spawn_on_free_port(|port| {
        spawn_server(
            port,
            cwd.path(),
            loom_dir.path().join("loom").to_str().unwrap(),
        )
    });

    let response =
        reqwest::blocking::get(format!("http://127.0.0.1:{}/projects", server.port())).unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK);
    assert_eq!(
        response.json::<Vec<mimux_wire::ProjectDto>>().unwrap(),
        Vec::new()
    );
}

#[test]
fn get_projects_returns_internal_server_error_when_loom_exits_unsuccessfully() {
    let loom_dir = stub_failing_loom();
    let cwd = tempfile::tempdir().expect("tempdir");
    let server = support::spawn_on_free_port(|port| {
        spawn_server(
            port,
            cwd.path(),
            loom_dir.path().join("loom").to_str().unwrap(),
        )
    });

    let response =
        reqwest::blocking::get(format!("http://127.0.0.1:{}/projects", server.port())).unwrap();

    assert_eq!(
        response.status(),
        reqwest::StatusCode::INTERNAL_SERVER_ERROR
    );
    assert_eq!(
        response.json::<mimux_wire::ApiErrorBody>().unwrap(),
        mimux_wire::ApiErrorBody {
            error: "internal server error".into(),
            path: None,
        },
    );
}
