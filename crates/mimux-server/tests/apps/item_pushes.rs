//! Pushes an app's items that start needing the user, through a real server and a stand-in push
//! service.

use std::{path::Path, time::Duration};

use axum::{body::Body, extract::State, http::header};
use futures_util::StreamExt as _;
use mimux_wire::pb::{self, project_service_client::ProjectServiceClient};
use tokio::sync::watch;
use tokio_stream::wrappers::WatchStream;

use super::{ConfiguredApp, spawn, write_config};
use crate::support::{self, push::FakePushService};

/// How long a push that should not go out gets to show up anyway.
const NO_PUSH_WAIT: Duration = Duration::from_secs(3);
const PUSH_WAIT: Duration = Duration::from_secs(10);

/// Serves an items feed that sends the latest of `snapshots` on each connection and each change.
fn serve_feed(socket: &Path, snapshots: watch::Receiver<String>) -> tokio::task::JoinHandle<()> {
    let listener = tokio::net::UnixListener::bind(socket).unwrap();
    let router = axum::Router::new()
        .route(
            "/mimux/v1/items",
            axum::routing::get(
                |State(snapshots): State<watch::Receiver<String>>| async move {
                    let events = WatchStream::new(snapshots)
                        .map(|snapshot| Ok::<_, !>(format!("event: items\ndata: {snapshot}\n\n")));
                    (
                        [(header::CONTENT_TYPE, "text/event-stream")],
                        Body::from_stream(events),
                    )
                },
            ),
        )
        .with_state(snapshots);
    tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    })
}

/// One item that needs the user since `since`, filed under `path` when it has one.
fn waiting(id: &str, since: &str, path: Option<&Path>) -> serde_json::Value {
    let mut item = serde_json::json!({
        "id": id,
        "title": format!("Round {id}"),
        "detail": format!("Picks for {id}"),
        "state": "needs_you",
        "since": since,
        "link": format!("rounds/{id}/"),
    });
    if let Some(path) = path {
        item["path"] = serde_json::json!(path);
    }
    item
}

fn snapshot(items: &[serde_json::Value]) -> String {
    serde_json::json!({ "items": items }).to_string()
}

fn later(seconds: i64) -> String {
    let now = jiff::Timestamp::now();
    (now + jiff::SignedDuration::from_secs(seconds)).to_string()
}

fn pushed_tags(
    push_service: &FakePushService,
    from: usize,
    device_secret: &web_push_native::p256::SecretKey,
) -> Vec<String> {
    let mut tags: Vec<String> = (from..push_service.count())
        .map(|index| {
            push_service.payload(index, device_secret)["notification"]["tag"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    tags.sort();
    tags
}

/// A server fronting `rounds` at `socket`, with a device subscribed to `push_service` and the
/// projects `GA` at `games` and paused `PA` at `paused`.
struct PushFixture {
    server: support::ServerProcess,
    push_service: FakePushService,
    device_secret: web_push_native::p256::SecretKey,
    socket: std::path::PathBuf,
    games: std::path::PathBuf,
    paused: std::path::PathBuf,
    _workspace: tempfile::TempDir,
    _sockets: tempfile::TempDir,
}

impl PushFixture {
    async fn start() -> Self {
        let workspace = tempfile::tempdir().unwrap();
        let sockets = tempfile::tempdir().unwrap();
        let socket = sockets.path().join("rounds.sock");
        let games = workspace.path().join("games");
        let paused = workspace.path().join("paused");
        std::fs::create_dir_all(&games).unwrap();
        std::fs::create_dir_all(&paused).unwrap();
        let config = write_config(
            workspace.path(),
            &[ConfiguredApp {
                id: "rounds",
                socket: &socket,
                start: &[],
            }],
        );
        let push_service = FakePushService::start().await;
        let server = spawn(workspace.path(), &config);
        let device_secret = support::push::register_device(server.port(), push_service.port).await;
        let mut projects = ProjectServiceClient::new(support::connect(server.port()).await);
        for (id, directory) in [("GA", &games), ("PA", &paused)] {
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
        projects
            .pause_project(pb::PauseProjectRequest {
                selection: Some(pb::pause_project_request::Selection::ProjectId(
                    "PA".to_owned(),
                )),
            })
            .await
            .unwrap();
        Self {
            server,
            push_service,
            device_secret,
            socket,
            games,
            paused,
            _workspace: workspace,
            _sockets: sockets,
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn items_that_start_needing_the_user_push_once_unless_their_app_is_shown() {
    let PushFixture {
        server,
        push_service,
        device_secret,
        socket,
        games,
        paused,
        _workspace,
        _sockets,
    } = PushFixture::start().await;
    let earlier = waiting("earlier", "2020-01-01T00:00:00Z", Some(&games));
    let (snapshots, feed) = watch::channel(snapshot(std::slice::from_ref(&earlier)));
    let _app = serve_feed(&socket, feed);
    let birdsong = waiting("birdsong", &later(0), Some(&games.join("birdsong")));
    snapshots
        .send(snapshot(&[
            earlier.clone(),
            birdsong,
            waiting("muted", &later(0), Some(&paused)),
            waiting("loose", &later(0), None),
        ]))
        .unwrap();
    assert!(push_service.wait_for(2, PUSH_WAIT).await);
    assert!(!push_service.wait_for(3, NO_PUSH_WAIT).await);
    assert_eq!(
        pushed_tags(&push_service, 0, &device_secret),
        ["app:rounds:birdsong", "app:rounds:loose"],
        "what needed the user before the server started, and a paused project's items, push nothing"
    );
    let filed = (0..2)
        .map(|index| push_service.payload(index, &device_secret)["notification"].clone())
        .find(|notification| notification["tag"] == "app:rounds:birdsong")
        .unwrap();
    assert_eq!(filed["title"], "App rounds \u{b7} Round birdsong");
    assert_eq!(filed["body"], "Picks for birdsong");
    assert_eq!(
        filed["navigate"],
        "https://mimux.example/workspaces/projects/ga/1/apps/rounds?link=rounds%2Fbirdsong%2F"
    );

    let mut shown = support::open_stream(
        server.port(),
        pb::stream_open::Request::AppItems(pb::WatchAppItemsRequest {
            summary: true,
            held_summary_fingerprint: None,
            viewed_app_id: Some("rounds".to_owned()),
        }),
    )
    .await;
    shown
        .message::<pb::WatchAppItemsResponse>()
        .await
        .unwrap()
        .unwrap();
    let again = waiting("birdsong", &later(1), Some(&games.join("birdsong")));
    let loose = waiting("loose", &later(1), None);
    snapshots
        .send(snapshot(&[earlier.clone(), again, loose.clone()]))
        .unwrap();
    assert!(
        !push_service.wait_for(3, NO_PUSH_WAIT).await,
        "nothing pushes while a client shows the app's tab"
    );

    drop(shown);
    tokio::time::sleep(Duration::from_millis(500)).await;
    let anew = waiting("birdsong", &later(2), Some(&games.join("birdsong")));
    snapshots.send(snapshot(&[earlier, anew, loose])).unwrap();
    assert!(push_service.wait_for(3, PUSH_WAIT).await);
    assert!(!push_service.wait_for(4, NO_PUSH_WAIT).await);
    assert_eq!(
        pushed_tags(&push_service, 2, &device_secret),
        ["app:rounds:birdsong"],
        "showing the tab cleared the item, which pushes when it needs the user anew"
    );
}
