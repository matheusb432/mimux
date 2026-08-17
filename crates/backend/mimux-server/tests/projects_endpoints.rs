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
printf '%s' '[{"id":"ZED","title":"zed-config","mux_session_name":"zed-work","source":{"kind":"directory","value":"~/projects/zed-cfg"},"git_remote":null,"is_paused":false,"affiliation":"personal","color":"#123456","groups":[]},{"id":"LOM","title":"loom","mux_session_name":"loom-tools","source":{"kind":"directory","value":"~/projects/loom"},"git_remote":null,"is_paused":false,"affiliation":"personal","color":null,"groups":[]}]'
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
        .env("HOME", "/h")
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
                project_id: mimux_models::ProjectId::try_new("LOM").unwrap(),
                project_name: mimux_models::ProjectName::try_new("loom").unwrap(),
                project_mux_session_name: mimux_models::ProjectMuxSessionName::try_new(
                    "loom-tools",
                )
                .unwrap(),
                project_path: mimux_models::ProjectPath::try_new("/h/projects/loom").unwrap(),
                project_color: mimux_models::ProjectColor::try_new("#f47700").unwrap(),
            },
            mimux_wire::ProjectDto {
                project_id: mimux_models::ProjectId::try_new("ZED").unwrap(),
                project_name: mimux_models::ProjectName::try_new("zed-config").unwrap(),
                project_mux_session_name: mimux_models::ProjectMuxSessionName::try_new("zed-work",)
                    .unwrap(),
                project_path: mimux_models::ProjectPath::try_new("/h/projects/zed-cfg").unwrap(),
                project_color: mimux_models::ProjectColor::try_new("#123456").unwrap(),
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
fn get_projects_returns_typed_unavailable_error_when_loom_exits_unsuccessfully() {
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

    assert_eq!(response.status(), reqwest::StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        response.json::<mimux_wire::ListProjectsApiError>().unwrap(),
        mimux_wire::ListProjectsApiError::Unavailable,
    );
}
