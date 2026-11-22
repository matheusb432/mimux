//! Two files in a task directory that hold one task ID, such as a stale copy a synchronizer
//! brought back, leave the project's other tasks readable and writable.

use std::time::Duration;

use anyhow::Context as _;
use pwf_client::pb;
use pwf_wire::doctor::CheckStatus;
use server::TestServer;

use super::server;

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

#[tokio::test]
async fn a_duplicated_id_leaves_the_other_tasks_readable_and_doctor_names_its_files()
-> anyhow::Result<()> {
    let server = TestServer::start(Duration::from_secs(5)).await?;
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
    create(&server, "Second task").await?;
    let original = tasks.join("FOO-0001.md");
    let stale = tasks.join("stale-copy.md");
    std::fs::copy(&original, &stale)?;

    assert_eq!(create(&server, "Third task").await?, "FOO-0003");
    let created = server
        .client
        .task()
        .get_task_record(pb::GetTaskRecordRequest {
            id: "FOO-0003".into(),
        })
        .await?;
    assert_eq!(
        created.record.map(|record| record.locator),
        Some(tasks.join("FOO-0003.md").display().to_string())
    );
    let listed = server
        .client
        .task()
        .list_tasks(pb::ListTasksRequest {
            project_id: Some("FOO".into()),
            detail: pb::ListDetail::Summary as i32,
            folding: pb::TaskListFolding::Flat as i32,
            ..Default::default()
        })
        .await?;
    let mut listed: Vec<String> = listed.tasks.into_iter().map(|task| task.id).collect();
    listed.sort();
    assert_eq!(listed, ["FOO-0002", "FOO-0003"]);
    let found = server
        .client
        .task()
        .search_tasks(pb::SearchTasksRequest {
            text: "task".into(),
            field: pb::TaskSearchField::All as i32,
            project_id: Some("FOO".into()),
            detail: pb::ListDetail::Summary as i32,
            ..Default::default()
        })
        .await?;
    let mut found: Vec<String> = found
        .found
        .into_iter()
        .filter_map(|found| found.task.map(|task| task.id))
        .collect();
    found.sort();
    assert_eq!(found, ["FOO-0002", "FOO-0003"]);

    let ambiguous = server
        .client
        .task()
        .get_task_record(pb::GetTaskRecordRequest {
            id: "FOO-0001".into(),
        })
        .await
        .unwrap_err()
        .to_string();
    for path in [&original, &stale] {
        assert!(
            ambiguous.contains(&path.display().to_string()),
            "{ambiguous}"
        );
    }
    let checks = server.client.settings().diagnose().await?;
    let duplicates = checks
        .iter()
        .find(|check| check.name == "duplicate task IDs")
        .context("doctor checks duplicate task IDs")?;
    assert_eq!(duplicates.status, CheckStatus::Warning);
    assert_eq!(
        duplicates.detail,
        format!(
            "1 task IDs held by more than one file: FOO-0001 ({}, {})",
            original.display(),
            stale.display()
        )
    );
    server.finish().await
}
