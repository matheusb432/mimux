#![cfg(test)]

//! Drives `GET /projects` through the real process with a stub loom executable.

use std::{
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Child, Command},
};

mod support;

/// Writes a stub `loom` executable that answers `projects list` with fixed TSV
/// rows, matching `mimux_infra::loom::LoomProjectClient`'s expected shape.
fn stub_loom_with_projects() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    let script = dir.path().join("loom");
    std::fs::write(
        &script,
        "#!/bin/sh\ncase \"$*\" in\n  'projects list') printf '/h/projects/zed-cfg\\tZED\\tzed-config\\n/h/projects/loom\\t\\tloom\\n' ;;\n  *) exit 1 ;;\nesac\n",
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
fn get_projects_returns_tracked_projects_sorted_by_tab() {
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
                session_name: "loom".into(),
                path: "/h/projects/loom".into(),
            },
            mimux_wire::ProjectDto {
                session_name: "zed".into(),
                path: "/h/projects/zed-cfg".into(),
            },
        ]
    );
}

#[test]
fn get_projects_returns_empty_list_when_loom_outputs_nothing() {
    // `/bin/true` is a real, successfully-exiting `loom` client that prints no TSV rows.
    let cwd = tempfile::tempdir().expect("tempdir");
    let server = support::spawn_on_free_port(|port| spawn_server(port, cwd.path(), "/bin/true"));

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
}
