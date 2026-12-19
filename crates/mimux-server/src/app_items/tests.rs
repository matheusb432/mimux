#![allow(clippy::unwrap_used, reason = "test setup and assertions")]

use std::{mem::DropGuard, path::Path};

use axum::{
    body::Body,
    extract::State,
    http::{StatusCode, header},
    response::{IntoResponse as _, Response},
    routing::get,
};
use bytes::Bytes;
use futures_util::{StreamExt as _, stream};
use mimux_models::apps::{AppName, AppSocketPath};
use tokio::sync::mpsc;

use super::*;

const SNAPSHOT: &str = "event: items\ndata: {\"items\":[{\"id\":\"a\",\"title\":\"Round a\",\
                        \"state\":\"needs_you\",\"link\":\"rounds/a/\"}]}\n\n";

async fn items(State(events): State<mpsc::UnboundedSender<&'static str>>) -> Response {
    let _ = events.send("opened");
    let closed = DropGuard::new(events, |events| {
        let _ = events.send("closed");
    });
    let body = stream::once(async { Ok::<_, !>(Bytes::from_static(SNAPSHOT.as_bytes())) })
        .chain(stream::pending())
        .map(move |chunk| {
            let _ = &closed;
            chunk
        });
    (
        [(header::CONTENT_TYPE, "text/event-stream")],
        Body::from_stream(body),
    )
        .into_response()
}

/// Serves a feed that sends one snapshot and stays open, reporting when each response opens
/// and closes.
fn serve_stub(
    socket: &Path,
) -> (
    mpsc::UnboundedReceiver<&'static str>,
    tokio::task::JoinHandle<()>,
) {
    let (sender, receiver) = mpsc::unbounded_channel();
    let listener = tokio::net::UnixListener::bind(socket).unwrap();
    let router = axum::Router::new()
        .route(items_feed::ITEMS_FEED_PATH, get(items))
        .route(
            items_feed::ICON_PATH,
            get(|| async { StatusCode::NOT_FOUND }),
        )
        .with_state(sender);
    let task = tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    (receiver, task)
}

const TIMING: AppItemsTiming = AppItemsTiming {
    idle: Duration::from_secs(90),
    retry_delay_min: Duration::from_millis(50),
    retry_delay_max: Duration::from_millis(200),
};

async fn feed_where(
    feeds: &mut watch::Receiver<AppFeeds>,
    wanted: impl Fn(&AppFeed) -> bool,
) -> Arc<AppFeed> {
    let feeds = tokio::time::timeout(
        Duration::from_secs(5),
        feeds.wait_for(|feeds| wanted(&feeds[0])),
    )
    .await
    .unwrap()
    .unwrap();
    Arc::clone(&feeds[0])
}

fn monitor_for_socket(socket: &Path) -> AppItemsMonitor {
    let apps = LocalApps::try_new(vec![LocalApp {
        id: AppId::try_new("stub".to_owned()).unwrap(),
        name: AppName::try_new("Stub".to_owned()).unwrap(),
        socket: AppSocketPath::try_new(socket.to_str().unwrap().to_owned()).unwrap(),
        start: None,
    }])
    .unwrap();
    AppItemsMonitor::new(Arc::new(apps), TIMING)
}

#[test]
fn push_dispatch_receives_a_snapshot_published_before_subscription() {
    let monitor = monitor_for_socket(Path::new("/example/app.sock"));
    let app = &monitor.0.apps.iter().next().unwrap().id;
    for event in ItemsFeedReader::default().push(SNAPSHOT.as_bytes()) {
        monitor.apply_event(0, app, event, &mut false);
    }

    let mut snapshots = monitor.subscribe_push_snapshots();
    assert!(snapshots.has_changed().unwrap());
    let current = snapshots.borrow_and_update();
    assert_eq!(current[0].as_ref().unwrap().as_slice()[0].id.as_ref(), "a");
}

#[tokio::test]
async fn feeds_open_while_the_monitor_runs_without_a_watcher_and_close_when_it_stops() {
    let directory = tempfile::tempdir().unwrap();
    let socket = directory.path().join("app.sock");
    let (mut stub, _server) = serve_stub(&socket);
    let monitor = monitor_for_socket(&socket);
    let (_projects, projects) = watch::channel(AppProjectPaths::default());
    let cancellation = CancellationToken::new();
    let running = tokio::spawn(monitor.clone().run(projects, cancellation.clone()));

    assert_eq!(
        tokio::time::timeout(Duration::from_secs(5), stub.recv())
            .await
            .unwrap(),
        Some("opened")
    );
    let mut feeds = monitor.subscribe();
    let followed = feed_where(&mut feeds, |feed| !feed.items.as_slice().is_empty()).await;
    assert_eq!(followed.state, AppFeedState::Following);
    assert_eq!(followed.items.as_slice()[0].title.as_ref(), "Round a");

    cancellation.cancel();
    running.await.unwrap();
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(5), stub.recv())
            .await
            .unwrap(),
        Some("closed")
    );
}

#[tokio::test]
async fn following_no_apps_waits_rather_than_ending() {
    let monitor = AppItemsMonitor::new(Arc::new(LocalApps::default()), TIMING);
    assert!(
        tokio::time::timeout(Duration::from_millis(50), monitor.follow_apps())
            .await
            .is_err(),
        "an empty follower that ends would end the monitor"
    );
}
