//! Details panels that follow an app's items under their projects.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    body::Body,
    extract::State,
    http::{HeaderMap, header},
};
use futures_util::StreamExt as _;
use mimux_wire::pb::{
    self, app_service_client::AppServiceClient, project_service_client::ProjectServiceClient,
};

use super::{ConfiguredApp, spawn, write_config};
use crate::support;

const ICON_SVG: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 1 1\"/>";

/// An app whose items feed sends `snapshot` and stays open until the stub stops, and whose icon
/// is `icon`; it records the headers of each feed request.
struct FeedStub {
    feeds: Arc<Mutex<Vec<HeaderMap>>>,
    stopping: tokio_util::sync::CancellationToken,
    task: tokio::task::JoinHandle<()>,
}

#[derive(Clone)]
struct FeedStubState {
    snapshot: String,
    icon: Vec<u8>,
    feeds: Arc<Mutex<Vec<HeaderMap>>>,
    stopping: tokio_util::sync::CancellationToken,
}

impl FeedStub {
    fn serve(socket: &Path, snapshot: String, icon: Vec<u8>) -> Self {
        let listener = tokio::net::UnixListener::bind(socket).unwrap();
        let feeds = Arc::new(Mutex::new(Vec::new()));
        let stopping = tokio_util::sync::CancellationToken::new();
        let state = FeedStubState {
            snapshot,
            icon,
            feeds: Arc::clone(&feeds),
            stopping: stopping.clone(),
        };
        let router = axum::Router::new()
            .route(
                "/mimux/v1/items",
                axum::routing::get(
                    |State(state): State<FeedStubState>, headers: HeaderMap| async move {
                        state.feeds.lock().unwrap().push(headers);
                        let event = format!("event: items\ndata: {}\n\n", state.snapshot);
                        let events = futures_util::stream::once(async move { Ok::<_, !>(event) })
                            .chain(futures_util::stream::pending())
                            .take_until(state.stopping.cancelled_owned());
                        (
                            [(header::CONTENT_TYPE, "text/event-stream")],
                            Body::from_stream(events),
                        )
                    },
                ),
            )
            .route(
                "/mimux/v1/icon",
                axum::routing::get(|State(state): State<FeedStubState>| async move {
                    ([(header::CONTENT_TYPE, "image/svg+xml")], state.icon)
                }),
            )
            .with_state(state);
        let task = tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        Self {
            feeds,
            stopping,
            task,
        }
    }

    /// Ends the open feeds, stops serving, and removes the socket.
    fn stop(self, socket: &Path) {
        self.stopping.cancel();
        self.task.abort();
        std::fs::remove_file(socket).unwrap();
    }
}

fn items_snapshot(path: &Path) -> String {
    serde_json::json!({
        "count_label": {"one": "round", "other": "rounds"},
        "items": [{
            "id": "birdsong/2",
            "title": "Birdsong, round 2",
            "state": "needs_you",
            "since": "2026-11-03T20:00:00Z",
            "path": path,
            "link": "rounds/birdsong/2/",
        }, {
            "id": "elsewhere/1",
            "title": "Elsewhere, round 1",
            "state": "done",
            "path": "/elsewhere",
            "link": "rounds/elsewhere/1/",
        }],
    })
    .to_string()
}

/// Follows the app items stream, keeping each app's latest response.
struct AppItemsWatch {
    stream: support::streaming::ClientStream,
    apps: std::collections::HashMap<String, pb::AppItems>,
}

impl AppItemsWatch {
    async fn open(port: u16) -> Self {
        let stream = support::open_stream(
            port,
            pb::stream_open::Request::AppItems(pb::WatchAppItemsRequest {
                held_summary_fingerprint: None,
                summary: false,
                viewed_app_id: None,
            }),
        )
        .await;
        Self {
            stream,
            apps: std::collections::HashMap::new(),
        }
    }

    /// Reads responses until `app`'s latest satisfies `wanted`, within ten seconds.
    async fn until(&mut self, app: &str, wanted: impl Fn(&pb::AppItems) -> bool) -> pb::AppItems {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(items) = self.apps.get(app).filter(|items| wanted(items)) {
                return items.clone();
            }
            let response = tokio::time::timeout_at(
                deadline,
                self.stream.message::<pb::WatchAppItemsResponse>(),
            )
            .await;
            assert!(
                response.is_ok(),
                "{app} never matched; last {:?}",
                self.apps.get(app)
            );
            let items = response.unwrap().unwrap().unwrap().app.unwrap();
            self.apps.insert(items.app_id.clone(), items);
        }
    }
}

fn item_projects(items: &pb::AppItems) -> Vec<(&str, Option<&str>)> {
    items
        .items
        .iter()
        .map(|item| (item.id.as_str(), item.project_id.as_deref()))
        .collect()
}

/// A server fronting `rounds`, whose feed files an item under `games/birdsong` and whose start
/// command would leave `starts`, and `large`, whose icon passes the bound; with projects `GA` at
/// `games` and `OT` at `other`.
struct ItemsFixture {
    stub: FeedStub,
    _large: FeedStub,
    server: support::ServerProcess,
    socket: PathBuf,
    starts: PathBuf,
    birdsong: PathBuf,
    _workspace: tempfile::TempDir,
    _sockets: tempfile::TempDir,
}

impl ItemsFixture {
    async fn start() -> Self {
        let workspace = tempfile::tempdir().unwrap();
        let sockets = tempfile::tempdir().unwrap();
        let socket = sockets.path().join("items.sock");
        let large_socket = sockets.path().join("large.sock");
        let starts = sockets.path().join("starts");
        let games = workspace.path().join("games");
        let birdsong = games.join("birdsong");
        let other = workspace.path().join("other");
        std::fs::create_dir_all(&birdsong).unwrap();
        std::fs::create_dir(&other).unwrap();
        let touch = format!("touch '{}'", starts.display());
        let config = write_config(
            workspace.path(),
            &[
                ConfiguredApp {
                    id: "rounds",
                    socket: &socket,
                    start: &["/bin/sh", "-c", &touch],
                },
                ConfiguredApp {
                    id: "large",
                    socket: &large_socket,
                    start: &[],
                },
            ],
        );
        let stub = FeedStub::serve(
            &socket,
            items_snapshot(&birdsong.join("sfx")),
            ICON_SVG.into(),
        );
        let large = FeedStub::serve(
            &large_socket,
            r#"{"items":[]}"#.to_owned(),
            format!("<svg>{}</svg>", " ".repeat(64 * 1024)).into(),
        );
        let server = spawn(workspace.path(), &config);
        let mut projects = ProjectServiceClient::new(support::connect(server.port()).await);
        for (id, directory) in [("GA", &games), ("OT", &other)] {
            projects
                .create_project(support::create_project_request(&support::new_project(
                    id,
                    id,
                    directory,
                    &id.to_lowercase(),
                )))
                .await
                .unwrap();
        }
        Self {
            stub,
            _large: large,
            server,
            socket,
            starts,
            birdsong,
            _workspace: workspace,
            _sockets: sockets,
        }
    }
}

#[tokio::test]
async fn details_follow_apps_items_under_their_projects_without_starting_apps() {
    let ItemsFixture {
        stub,
        _large,
        server,
        socket,
        starts,
        birdsong,
        _workspace,
        _sockets,
    } = ItemsFixture::start().await;
    let mut projects = ProjectServiceClient::new(support::connect(server.port()).await);
    let mut watch = AppItemsWatch::open(server.port()).await;
    let followed = watch
        .until("rounds", |items| {
            items.icon.is_some()
                && item_projects(items).first() == Some(&("birdsong/2", Some("GA")))
        })
        .await;
    assert_eq!(followed.state(), pb::AppItemsFeedState::Following);
    assert_eq!(item_projects(&followed)[1], ("elsewhere/1", None));
    assert_eq!(followed.count_label.unwrap().other, "rounds");
    assert_eq!(followed.items[0].state(), pb::AppItemState::NeedsYou);
    assert_eq!(
        followed.items[0].since_unix_micros,
        Some(1_793_736_000_000_000)
    );
    let icon = followed.icon.unwrap();
    assert_eq!(
        (icon.format(), icon.data.as_slice()),
        (pb::AppIconFormat::Svg, ICON_SVG.as_bytes())
    );
    let large = watch
        .until("large", |items| {
            items.state() == pb::AppItemsFeedState::Following
        })
        .await;
    assert!(large.icon.is_none(), "an icon past 64 KiB is dropped");
    let feed_request = stub.feeds.lock().unwrap()[0].clone();
    assert_eq!(feed_request[header::ACCEPT], "text/event-stream");
    assert_eq!(feed_request[header::HOST], "localhost");
    assert_eq!(feed_request["mimux-apps-version"], "1");

    projects
        .update_project(pb::UpdateProjectRequest {
            project_id: "OT".to_owned(),
            changes: Some(pb::ProjectChanges {
                directory: Some(birdsong.to_str().unwrap().to_owned()),
                ..Default::default()
            }),
            acknowledged_warnings: vec![pb::ProjectUpdateWarning::DirectoryRenamed.into()],
        })
        .await
        .unwrap();
    watch
        .until("rounds", |items| {
            item_projects(items).first() == Some(&("birdsong/2", Some("OT")))
        })
        .await;

    stub.stop(&socket);
    let stopped = watch
        .until("rounds", |items| {
            items.state() == pb::AppItemsFeedState::Unreachable
        })
        .await;
    assert_eq!(stopped.items, []);
    assert!(stopped.icon.is_some(), "the last good icon stays");
    let listed = AppServiceClient::new(support::connect(server.port()).await)
        .list_apps(pb::ListAppsRequest {})
        .await
        .unwrap()
        .into_inner();
    assert!(listed.apps[0].icon.is_some());

    let _returned = FeedStub::serve(
        &socket,
        items_snapshot(&birdsong.join("sfx")),
        ICON_SVG.into(),
    );
    watch
        .until("rounds", |items| {
            items.state() == pb::AppItemsFeedState::Following && !items.items.is_empty()
        })
        .await;
    assert!(!starts.exists(), "following items never starts an app");
}
