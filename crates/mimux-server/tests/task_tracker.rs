#![cfg(unix)]
#![allow(clippy::unwrap_used, reason = "test setup and assertions")]

//! Drives the task tracker's reads and adds through a real server's tasks module.

use mimux_models::task_tracker::{TrackedTask, TrackedTaskDraft, TrackedTaskListing};
use mimux_wire::pb::{self, task_tracker_service_client::TaskTrackerServiceClient};
use prost::Message as _;
use tonic::Code;

use crate::support;

/// Starts with `-`, which reaches pwf as the title's text rather than a flag.
const SHORTHAND: &str = "-e high: fix the chart / keep the axes";

struct TrackerFixture {
    client: TaskTrackerServiceClient<support::Channel>,
    _server: support::ServerProcess,
    _root: tempfile::TempDir,
}

/// A hermetic server whose tasks module holds project ALP with two active tasks.
async fn fixture() -> TrackerFixture {
    let root = tempfile::tempdir().unwrap();
    let data_home = root.path().join(".run/dev-state/data");
    support::migrate_data_home(&data_home);
    support::seed_tasks(
        &data_home,
        "ALP",
        &root.path().join("tasks"),
        &[("ALP-0001", "draw the chart"), ("ALP-0002", "ship")],
    );
    let server = support::spawn_on_free_port(|port| {
        support::server_command(root.path(), &[])
            .args([
                "--hermetic",
                "--port",
                &port.to_string(),
                "--interface",
                "127.0.0.1",
            ])
            .args(support::WEBTRANSPORT_PORT_EPHEMERAL_ARGS)
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap()
    });
    let client = TaskTrackerServiceClient::new(support::connect(server.port()).await);
    TrackerFixture {
        client,
        _server: server,
        _root: root,
    }
}

fn reason(status: &tonic::Status) -> pb::ErrorReason {
    pb::ErrorDetail::decode(status.details()).unwrap().reason()
}

async fn listing(fixture: &mut TrackerFixture) -> TrackedTaskListing {
    TrackedTaskListing::try_from(
        fixture
            .client
            .list_tracked_tasks(pb::ListTrackedTasksRequest {})
            .await
            .unwrap()
            .into_inner(),
    )
    .unwrap()
}

fn add_request(request_id: &str) -> pb::AddTrackedTaskRequest {
    pb::AddTrackedTaskRequest {
        project_id: "ALP".to_owned(),
        shorthand: SHORTHAND.to_owned(),
        request_id: request_id.to_owned(),
    }
}

fn draft_request() -> pb::DraftTrackedTaskRequest {
    pb::DraftTrackedTaskRequest {
        project_id: "ALP".to_owned(),
        shorthand: SHORTHAND.to_owned(),
    }
}

#[tokio::test]
async fn tasks_and_session_options_come_from_the_tasks_module() {
    let mut fixture = fixture().await;

    let listing = listing(&mut fixture).await;
    let mut tasks: Vec<(&str, &str)> = listing
        .tasks
        .iter()
        .map(|task| (task.id.as_ref(), task.title.as_ref()))
        .collect();
    tasks.sort_unstable();
    assert_eq!(
        tasks,
        [("ALP-0001", "draw the chart"), ("ALP-0002", "ship")]
    );
    assert_eq!(listing.tasks[0].created_on.to_string(), "2026-03-04");
    assert_eq!(listing.skipped_task_count, 0);

    let options = mimux_models::task_session::TaskSessionOptions::try_from(
        fixture
            .client
            .get_task_session_options(pb::GetTaskSessionOptionsRequest {})
            .await
            .unwrap()
            .into_inner(),
    )
    .unwrap();
    assert_eq!(options.snippets[0].id.as_str(), "w");
    assert_ne!(options.agents.len(), 0);
}

#[tokio::test]
async fn adding_returns_the_task_and_a_retry_with_its_request_id_adds_nothing_more() {
    let mut fixture = fixture().await;

    for _attempt in 0..2 {
        let task = TrackedTask::try_from(
            fixture
                .client
                .add_tracked_task(add_request("picker-7"))
                .await
                .unwrap()
                .into_inner(),
        )
        .unwrap();
        assert_eq!(
            (task.id.as_ref(), task.title.as_ref()),
            ("ALP-0003", "-e high: fix the chart")
        );
        assert!(task.body.as_str().contains("keep the axes"), "{task:?}");
    }
    assert_eq!(listing(&mut fixture).await.tasks.len(), 3);
}

#[tokio::test]
async fn drafting_renders_the_task_without_adding_it() {
    let mut fixture = fixture().await;

    let draft = TrackedTaskDraft::try_from(
        fixture
            .client
            .draft_tracked_task(draft_request())
            .await
            .unwrap()
            .into_inner(),
    )
    .unwrap();
    assert_eq!(draft.title.as_ref(), "-e high: fix the chart");
    assert!(draft.body.as_str().contains("keep the axes"), "{draft:?}");
    assert_eq!(listing(&mut fixture).await.tasks.len(), 2);
}

#[tokio::test]
async fn adding_to_an_unknown_project_answers_with_the_modules_reason() {
    let mut fixture = fixture().await;

    let unknown = fixture
        .client
        .add_tracked_task(pb::AddTrackedTaskRequest {
            project_id: "ZZZ".to_owned(),
            ..add_request("picker-8")
        })
        .await
        .unwrap_err();
    assert_ne!(unknown.code(), Code::Ok);
    assert_eq!(reason(&unknown), pb::ErrorReason::TaskTrackerFailed);
}
