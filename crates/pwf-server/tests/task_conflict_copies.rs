//! The task-file worker resolves Syncthing conflict copies that two boxes left in a shared task
//! directory.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use pwf_client::pb;
use pwf_models::{change::BoxName, replication::ReplicationConfig};
use pwf_server::{AppState, ReplicationTiming};

#[allow(dead_code)]
#[path = "support/server.rs"]
mod server;
use server::TestServer;

const COPY: &str = "FOO-0001.sync-conflict-20261024-153012-ABCDEF7.md";
const RESOLUTION_TIMEOUT: Duration = Duration::from_secs(10);

async fn fixture(
    configure: impl FnOnce(AppState) -> AppState,
) -> anyhow::Result<(TestServer, PathBuf)> {
    let server = TestServer::start_with(Duration::from_secs(5), configure).await?;
    let tasks = server.root.path().join("tasks");
    std::fs::create_dir(&tasks)?;
    server
        .client
        .project()
        .add_project(pb::AddProjectRequest {
            fields: Some(pb::ProjectFields {
                id: "FOO".into(),
                title: "foo".into(),
                tasks_kind: "directory".into(),
                tasks_path: tasks.display().to_string(),
                ..Default::default()
            }),
        })
        .await?;
    create(&server, "First task").await?;
    Ok((server, tasks))
}

async fn create(server: &TestServer, title: &str) -> anyhow::Result<String> {
    Ok(server
        .client
        .task()
        .create_task(pb::CreateTaskRequest {
            project_id: "FOO".into(),
            content: Some(pb::create_task_request::Content::Shorthand(title.into())),
            ..Default::default()
        })
        .await?
        .id)
}

async fn titles(server: &TestServer) -> anyhow::Result<Vec<String>> {
    let response = server
        .client
        .task()
        .list_tasks(pb::ListTasksRequest {
            project_id: Some("FOO".into()),
            detail: pb::ListDetail::Summary as i32,
            folding: pb::TaskListFolding::Flat as i32,
            order: Some(pb::OrderSpec {
                field: pb::OrderField::Id as i32,
                direction: pb::OrderDirection::Asc as i32,
            }),
            ..Default::default()
        })
        .await?;
    Ok(response
        .tasks
        .into_iter()
        .map(|task| format!("{} {}", task.id, task.heading))
        .collect())
}

/// A different task that the other box created under the same ID while the boxes were apart.
fn other_task_copy() -> String {
    "---\nid: FOO-0001\ntitle: \"Created on the other box\"\nstatus: active\ncreated_at: 2026-10-24T10:05:00-03:00\n---\n\nIts own body\n".into()
}

async fn wait_until(condition: impl Fn() -> bool) -> anyhow::Result<()> {
    tokio::time::timeout(RESOLUTION_TIMEOUT, async {
        while !condition() {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await?;
    Ok(())
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

#[tokio::test]
async fn a_copy_holding_another_task_moves_to_a_fresh_id_with_its_plan() -> anyhow::Result<()> {
    let (server, tasks) = fixture(|state| state).await?;
    std::fs::write(
        tasks.join("FOO-0001.plan.sync-conflict-20261024-153013-ABCDEF7.md"),
        "# The other box's plan\n",
    )?;
    std::fs::write(tasks.join(COPY), other_task_copy())?;

    wait_until(|| tasks.join("FOO-0002.md").exists() && !tasks.join(COPY).exists()).await?;

    let moved = read(&tasks.join("FOO-0002.md"));
    assert_eq!(
        moved,
        other_task_copy().replace("id: FOO-0001", "id: FOO-0002")
    );
    assert_eq!(
        read(&tasks.join("FOO-0002.plan.md")),
        "# The other box's plan\n"
    );
    assert_eq!(
        titles(&server).await?,
        ["FOO-0001 First task", "FOO-0002 Created on the other box"]
    );
    assert_eq!(create(&server, "Next task").await?, "FOO-0003");
    server.finish().await
}

#[tokio::test]
async fn a_copy_of_the_same_task_edited_on_both_boxes_stays_for_review() -> anyhow::Result<()> {
    let (server, tasks) = fixture(|state| state).await?;
    let original = read(&tasks.join("FOO-0001.md"));
    let edited = original.replace("First task", "First task, renamed on the other box");
    std::fs::write(tasks.join(COPY), &edited)?;
    // A later file event proves the worker has processed the copy's directory.
    std::fs::write(tasks.join(COPY.replace("ABCDEF7", "BCDEFG2")), &original)?;

    wait_until(|| !tasks.join(COPY.replace("ABCDEF7", "BCDEFG2")).exists()).await?;

    assert_eq!(read(&tasks.join(COPY)), edited);
    assert_eq!(titles(&server).await?, ["FOO-0001 First task"]);
    server.finish().await
}

#[tokio::test]
async fn other_boxes_leave_copies_to_the_resolver_for_the_grace_period() -> anyhow::Result<()> {
    let config = ReplicationConfig::try_new(
        BoxName::try_new("gus")?,
        std::env::temp_dir().join("pwf-conflict-test-peers"),
        vec![BoxName::try_new("desktop")?],
        None,
    )?;
    let timing = ReplicationTiming {
        conflict_copy_grace: Duration::from_millis(400),
        ..ReplicationTiming::default()
    };
    let (server, tasks) = fixture(|state| {
        state
            .with_replication(config)
            .with_replication_timing(timing)
    })
    .await?;
    std::fs::write(tasks.join(COPY), other_task_copy())?;
    let written = std::time::Instant::now();

    wait_until(|| tasks.join("FOO-0002.md").exists() && !tasks.join(COPY).exists()).await?;

    assert!(written.elapsed() >= Duration::from_millis(400));
    server.finish().await
}
