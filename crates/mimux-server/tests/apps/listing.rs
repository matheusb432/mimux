//! Which apps are listed and whether they answer, and when opening one starts it.

use std::{
    os::unix::{fs::PermissionsExt as _, net::UnixListener},
    path::PathBuf,
    time::Duration,
};

use axum::http::{StatusCode, header};
use mimux_wire::pb::{self, ErrorReason, app_service_client::AppServiceClient};

use super::{ConfiguredApp, StubApp, mount, pair, reason, spawn, write_config};
use crate::support;

async fn list_states(port: u16) -> Vec<(String, pb::LocalAppState)> {
    AppServiceClient::new(support::connect(port).await)
        .list_apps(pb::ListAppsRequest {})
        .await
        .unwrap()
        .into_inner()
        .apps
        .into_iter()
        .map(|app| {
            let state = app.state();
            (app.id, state)
        })
        .collect()
}

#[tokio::test]
async fn listed_apps_report_whether_their_socket_answers_without_starting_them() {
    let workspace = tempfile::tempdir().unwrap();
    let sockets = tempfile::tempdir().unwrap();
    let ready = sockets.path().join("ready.sock");
    let _listener = UnixListener::bind(&ready).unwrap();
    let stopped = sockets.path().join("stopped.sock");
    let config = write_config(
        workspace.path(),
        &[
            ConfiguredApp {
                id: "ready",
                socket: &ready,
                start: &["/bin/true"],
            },
            ConfiguredApp {
                id: "stopped",
                socket: &stopped,
                start: &["/bin/true", "stopped"],
            },
        ],
    );
    let server = spawn(workspace.path(), &config);

    let apps = AppServiceClient::new(support::connect(server.port()).await)
        .list_apps(pb::ListAppsRequest {})
        .await
        .unwrap()
        .into_inner()
        .apps;

    let listed: Vec<_> = apps
        .iter()
        .map(|app| (app.id.as_str(), app.name.as_str(), app.state()))
        .collect();
    assert_eq!(
        listed,
        [
            ("ready", "App ready", pb::LocalAppState::Ready),
            ("stopped", "App stopped", pb::LocalAppState::Stopped),
        ]
    );
    assert_eq!(apps[1].start_command, ["/bin/true", "stopped"]);
    assert!(!stopped.exists());
}

#[tokio::test]
async fn an_invalid_app_list_serves_no_apps() {
    let workspace = tempfile::tempdir().unwrap();
    let config = workspace.path().join("config.toml");
    std::fs::write(
        &config,
        support::named_config(
            "[[apps]]\nid = \"a\"\nname = \"A\"\nsocket = \"/a.sock\"\nport = 80\n",
        ),
    )
    .unwrap();
    let server = spawn(workspace.path(), &config);

    assert_eq!(list_states(server.port()).await, []);
}

async fn serve_once_started(starts: PathBuf, socket: PathBuf) -> StubApp {
    while !starts.exists() {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    StubApp::serve(&socket)
}

#[tokio::test]
async fn opening_a_stopped_app_starts_it_once_a_minute_and_frames_never_start_it() {
    let workspace = tempfile::tempdir().unwrap();
    let sockets = tempfile::tempdir().unwrap();
    let socket = sockets.path().join("lazy.sock");
    let starts = sockets.path().join("starts");
    let start = sockets.path().join("start.sh");
    std::fs::write(
        &start,
        format!("#!/bin/sh\nprintf 'start\\n' >> '{}'\n", starts.display()),
    )
    .unwrap();
    std::fs::set_permissions(&start, std::fs::Permissions::from_mode(0o755)).unwrap();
    let broken = sockets.path().join("broken.sock");
    let config = write_config(
        workspace.path(),
        &[
            ConfiguredApp {
                id: "lazy",
                socket: &socket,
                start: &[start.to_str().unwrap()],
            },
            ConfiguredApp {
                id: "broken",
                socket: &broken,
                start: &["/bin/sh", "-c", "exit 3"],
            },
            ConfiguredApp {
                id: "manual",
                socket: &sockets.path().join("manual.sock"),
                start: &[],
            },
        ],
    );
    let server = spawn(workspace.path(), &config);
    let origin = format!("http://127.0.0.1:{}", server.port());
    let (cookie, _) = pair(server.port(), &origin).await;
    // The start command only records that it ran; the test serves the socket once it has.
    let serving = tokio::spawn(serve_once_started(starts.clone(), socket.clone()));

    let url = mount(&origin, Some(&cookie), "lazy", "", None)
        .await
        .unwrap();
    let app = serving.await.unwrap();
    assert_eq!(std::fs::read_to_string(&starts).unwrap(), "start\n");
    let client = reqwest::Client::new();
    assert_eq!(
        client
            .get(format!("{origin}{url}"))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );

    drop(app);
    std::fs::remove_file(&socket).unwrap();
    let stopped = client.get(format!("{origin}{url}")).send().await.unwrap();
    assert_eq!(stopped.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(stopped.headers().contains_key(header::RETRY_AFTER));
    let again = mount(&origin, Some(&cookie), "lazy", "", None)
        .await
        .unwrap_err();
    assert_eq!(
        (again.code(), reason(&again)),
        (tonic::Code::Unavailable, ErrorReason::AppStopped)
    );
    assert_eq!(std::fs::read_to_string(&starts).unwrap(), "start\n");

    let failed = mount(&origin, Some(&cookie), "broken", "", None)
        .await
        .unwrap_err();
    assert_eq!(
        (failed.code(), reason(&failed)),
        (tonic::Code::Unavailable, ErrorReason::AppStartFailed)
    );
    let manual = mount(&origin, Some(&cookie), "manual", "", None)
        .await
        .unwrap_err();
    assert_eq!(reason(&manual), ErrorReason::AppStopped);
    assert_eq!(
        list_states(server.port()).await,
        [
            ("lazy".to_owned(), pb::LocalAppState::Stopped),
            ("broken".to_owned(), pb::LocalAppState::StartFailed),
            ("manual".to_owned(), pb::LocalAppState::Stopped),
        ]
    );
}
