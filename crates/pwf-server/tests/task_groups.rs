//! Task groups and folded task lists through a real listener.

use std::time::Duration;

use pwf_client::{ClientError, pb};
use tonic::Code;

#[allow(dead_code)]
#[path = "support/server.rs"]
mod server;
use server::TestServer;

async fn fixture() -> anyhow::Result<TestServer> {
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
    Ok(server)
}

async fn create(
    server: &TestServer,
    title: &str,
    blocked_by: &[&str],
    group: Option<&str>,
) -> anyhow::Result<pb::CreateTaskResponse> {
    Ok(server
        .client
        .task()
        .create_task(pb::CreateTaskRequest {
            project_id: "FOO".into(),
            content: Some(pb::create_task_request::Content::Shorthand(title.into())),
            blocked_by: blocked_by.iter().map(ToString::to_string).collect(),
            group: group.map(Into::into),
            ..Default::default()
        })
        .await?)
}

fn list(folding: pb::TaskListFolding, group: Option<&str>) -> pb::ListTasksRequest {
    pb::ListTasksRequest {
        project_id: Some("FOO".into()),
        detail: pb::ListDetail::Summary as i32,
        order: Some(pb::OrderSpec {
            field: pb::OrderField::Id as i32,
            direction: pb::OrderDirection::Asc as i32,
        }),
        folding: folding as i32,
        group: group.map(Into::into),
        ..Default::default()
    }
}

/// `ID(count)` for task rows and `path(count)~REPRESENTATIVE[members]` for group rows.
fn shape(rows: &[pb::TaskListRow]) -> Vec<String> {
    rows.iter()
        .map(|row| match &row.row {
            Some(pb::task_list_row::Row::Task(row)) => task_shape(row),
            Some(pb::task_list_row::Row::Group(group)) => format!(
                "{}({})~{}[{}]",
                group.path,
                group.member_count,
                group
                    .representative
                    .as_ref()
                    .map_or("?", |task| task.id.as_str()),
                shape(&group.members).join(" ")
            ),
            None => "?".to_string(),
        })
        .collect()
}

fn task_shape(row: &pb::TaskListTaskRow) -> String {
    let id = row.task.as_ref().map_or("?", |task| task.id.as_str());
    let dependents: Vec<String> = row.dependents.iter().map(task_shape).collect();
    if dependents.is_empty() {
        format!("{id}({})", row.dependent_count)
    } else {
        format!("{id}({})[{}]", row.dependent_count, dependents.join(" "))
    }
}

async fn groups(server: &TestServer) -> anyhow::Result<Vec<(String, u64)>> {
    Ok(server
        .client
        .task()
        .list_task_groups(pb::ListTaskGroupsRequest {
            project_id: "FOO".into(),
        })
        .await?
        .groups
        .into_iter()
        .map(|group| (group.path, group.open_member_count))
        .collect())
}

fn code<T: std::fmt::Debug>(result: Result<T, ClientError>) -> Option<Code> {
    match result {
        Err(ClientError::Rpc(status)) => Some(status.code()),
        _ => None,
    }
}

#[tokio::test]
async fn lists_fold_blockers_and_groups_and_flat_lists_mark_every_task() -> anyhow::Result<()> {
    let server = fixture().await?;
    create(&server, "Blocker", &[], None).await?;
    create(&server, "Followup", &["FOO-0001"], None).await?;
    let created = create(&server, "Docs", &[], Some("release_prep/docs")).await?;
    assert_eq!(
        created.created_groups,
        ["release_prep", "release_prep/docs"]
    );
    create(
        &server,
        "Grouped blocked",
        &["FOO-0001"],
        Some("release_prep"),
    )
    .await?;

    let folded = server
        .client
        .task()
        .list_tasks(list(pb::TaskListFolding::Unspecified, None))
        .await?;
    assert_eq!(folded.tasks, []);
    assert_eq!(
        shape(&folded.rows),
        ["FOO-0001(1)", "release_prep(2)~FOO-0003[]"]
    );

    let tree = server
        .client
        .task()
        .list_tasks(list(pb::TaskListFolding::Tree, None))
        .await?;
    assert_eq!(
        shape(&tree.rows),
        [
            "FOO-0001(1)[FOO-0002(0)]",
            "release_prep(2)~FOO-0003[release_prep/docs(1)~FOO-0003[FOO-0003(0)] FOO-0004(0)]"
        ]
    );

    let flat = server
        .client
        .task()
        .list_tasks(list(pb::TaskListFolding::Flat, None))
        .await?;
    assert_eq!(flat.rows, []);
    let marks: Vec<(&str, bool, Option<&str>)> = flat
        .tasks
        .iter()
        .map(|task| (task.id.as_str(), task.blocked, task.group.as_deref()))
        .collect();
    assert_eq!(
        marks,
        [
            ("FOO-0001", false, None),
            ("FOO-0002", true, None),
            ("FOO-0003", false, Some("release_prep/docs")),
            ("FOO-0004", true, Some("release_prep")),
        ]
    );

    let subtree = server
        .client
        .task()
        .list_tasks(list(pb::TaskListFolding::Unspecified, Some("docs")))
        .await?;
    assert_eq!(shape(&subtree.rows), ["FOO-0003(0)"]);
    server.finish().await
}

#[tokio::test]
async fn group_edits_fold_choices_and_accepted_proposals_change_later_lists() -> anyhow::Result<()>
{
    let server = fixture().await?;
    create(&server, "Blocker", &[], None).await?;
    create(&server, "Followup", &["FOO-0001"], None).await?;
    create(&server, "Docs", &[], Some("release_prep/docs")).await?;
    assert_eq!(
        groups(&server).await?,
        [
            ("release_prep".to_string(), 0),
            ("release_prep/docs".to_string(), 1)
        ]
    );

    let tasks = server.client.task();
    tasks
        .update_task_group(pb::UpdateTaskGroupRequest {
            project_id: "FOO".into(),
            name: "docs".into(),
            new_name: Some("guides".into()),
            parent: Some(pb::StringPatchField {
                operation: Some(pb::string_patch_field::Operation::Clear(pb::ClearField {})),
            }),
        })
        .await?;
    tasks
        .delete_task_group(pb::DeleteTaskGroupRequest {
            project_id: "FOO".into(),
            name: "release_prep".into(),
        })
        .await?;
    assert_eq!(groups(&server).await?, [("guides".to_string(), 1)]);
    let record = tasks
        .get_task_record(pb::GetTaskRecordRequest {
            id: "FOO-0003".into(),
        })
        .await?;
    assert_eq!(record.group.as_deref(), Some("guides"));
    let inspection = tasks
        .get_task_inspection(pb::GetTaskInspectionRequest {
            id: "FOO-0003".to_string(),
            include_body: false,
        })
        .await?;
    assert_eq!(
        inspection.group.map(|group| group.to_string()),
        Some("guides".to_string())
    );

    tasks
        .update_task(pb::UpdateTaskRequest {
            id: "FOO-0002".into(),
            fold_choice: Some(pb::TaskFoldChoice::Independent as i32),
            ..Default::default()
        })
        .await?;
    let independent = tasks
        .list_tasks(list(pb::TaskListFolding::Unspecified, None))
        .await?;
    assert_eq!(
        shape(&independent.rows),
        ["FOO-0001(0)", "FOO-0002(0)", "guides(1)~FOO-0003[]"]
    );

    let accept = pb::ApplyTaskGroupingRequest {
        project_id: "FOO".into(),
        folds: Vec::new(),
        groups: vec![pb::AcceptedTaskGroup {
            name: "backend".into(),
            parent: None,
            member_ids: vec!["FOO-0001".into(), "FOO-0002".into()],
        }],
    };
    tasks.apply_task_grouping(accept.clone()).await?;
    assert_eq!(
        groups(&server).await?,
        [("backend".to_string(), 2), ("guides".to_string(), 1)]
    );
    assert_eq!(
        code(tasks.apply_task_grouping(accept).await),
        Some(Code::FailedPrecondition)
    );
    assert_eq!(
        code(
            tasks
                .list_tasks(pb::ListTasksRequest {
                    project_id: None,
                    ..list(pb::TaskListFolding::Unspecified, Some("guides"))
                })
                .await
        ),
        Some(Code::InvalidArgument)
    );
    assert_eq!(
        code(
            tasks
                .list_tasks(list(pb::TaskListFolding::Unspecified, Some("missing")))
                .await
        ),
        Some(Code::NotFound)
    );
    server.finish().await
}
