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
                title: "search".into(),
                tasks_kind: "directory".into(),
                tasks_path: tasks.display().to_string(),
                ..Default::default()
            }),
        })
        .await?;
    Ok(server)
}

fn request(text: &str) -> pb::SearchTasksRequest {
    pb::SearchTasksRequest {
        text: text.into(),
        field: pb::TaskSearchField::All as i32,
        project_id: Some("FOO".into()),
        detail: pb::ListDetail::Detailed as i32,
        ..Default::default()
    }
}

fn write(server: &TestServer, number: usize, title: &str, body: &str) -> std::io::Result<String> {
    write_in(server, "tasks", number, title, body)
}

fn write_in(
    server: &TestServer,
    folder: &str,
    number: usize,
    title: &str,
    body: &str,
) -> std::io::Result<String> {
    let text = format!(
        "---\nid: FOO-{number:04}\ntitle: {title}\nstatus: active\ncreated_at: 2026-01-01T00:00:00Z\n---\n\n{body}\n"
    );
    std::fs::write(
        server
            .root
            .path()
            .join(format!("{folder}/FOO-{number:04}.md")),
        &text,
    )?;
    Ok(text)
}

fn ids(result: &pb::SearchTasksResponse) -> Vec<&str> {
    result
        .found
        .iter()
        .filter_map(|found| found.task.as_ref().map(|task| task.id.as_str()))
        .collect()
}

fn code(error: ClientError) -> Option<Code> {
    match error {
        ClientError::Rpc(status) | ClientError::Unanswered(status) => Some(status.code()),
        _ => None,
    }
}

async fn create_grouped(
    server: &TestServer,
    title: &str,
    body: &str,
    group: Option<&str>,
) -> anyhow::Result<pb::CreateTaskResponse> {
    Ok(server
        .client
        .task()
        .create_task(pb::CreateTaskRequest {
            project_id: "FOO".into(),
            content: Some(pb::create_task_request::Content::Body(pb::CreateTaskBody {
                title: title.into(),
                body: body.into(),
            })),
            group: group.map(Into::into),
            ..Default::default()
        })
        .await?)
}

async fn claim_task(
    server: &TestServer,
    id: &str,
) -> anyhow::Result<pwf_client::task::TaskClaimStream> {
    let mut claim = server
        .client
        .task()
        .claim_task(pb::ClaimTaskRequest {
            task_id: id.into(),
            agent: "search-test".into(),
            ..Default::default()
        })
        .await?;
    assert!(matches!(
        claim.next().await?.and_then(|response| response.event),
        Some(pb::claim_task_response::Event::Granted(_))
    ));
    Ok(claim)
}

#[tokio::test]
async fn search_attaches_claims_to_each_matched_task() -> anyhow::Result<()> {
    let server = fixture().await?;
    for number in 1..=3 {
        write(&server, number, "Needle", "authored body")?;
    }
    let _claims = [
        claim_task(&server, "FOO-0001").await?,
        claim_task(&server, "FOO-0003").await?,
    ];
    let response = server.client.task().search_tasks(request("needle")).await?;
    assert_eq!(response.found.len(), 3);
    assert_eq!(response.hidden, 0);
    for found in response.found {
        let task = found.task.unwrap();
        match task.id.as_str() {
            "FOO-0001" | "FOO-0003" => {
                let claim = task.claim.unwrap();
                assert_eq!(claim.task_id, task.id);
                assert_eq!(claim.agent, "search-test");
            }
            "FOO-0002" => assert!(task.claim.is_none()),
            other => anyhow::bail!("unexpected search result {other}"),
        }
    }
    server.finish().await
}

#[tokio::test]
async fn searches_ranked_text_with_server_defaults_and_validate_requests() -> anyhow::Result<()> {
    let server = fixture().await?;
    write(&server, 1, "Body match", "🙂 café session")?;
    write(&server, 2, "\"  Session   launcher  \"", "body")?;
    write(&server, 3, "Sessoin recovery", "body")?;
    std::fs::write(
        server.root.path().join("config.toml"),
        "default_query_limit = 2\n",
    )?;
    let result = server
        .client
        .task()
        .search_tasks(request("session"))
        .await?;
    assert_eq!(ids(&result), ["FOO-0002", "FOO-0001"]);
    assert_eq!(result.hidden, 1);
    assert_eq!(
        result.found[0].task.as_ref().unwrap().heading,
        "Session launcher"
    );
    assert_eq!(result.found[0].indices, (9..16).collect::<Vec<_>>());
    let mut query = request("cafe");
    query.field = pb::TaskSearchField::Body as i32;
    let result = server.client.task().search_tasks(query).await?;
    assert_eq!(ids(&result), ["FOO-0001"]);
    assert_eq!(result.found[0].indices, [3, 4, 5, 6]);
    let mut query = request("session");
    query.field = pb::TaskSearchField::Title as i32;
    assert_eq!(
        ids(&server.client.task().search_tasks(query).await?),
        ["FOO-0002", "FOO-0003"]
    );
    for query in [
        request(" "),
        request(&"x".repeat(4097)),
        request(&"a ".repeat(65)),
        pb::SearchTasksRequest {
            limit: Some(0),
            ..request("session")
        },
        pb::SearchTasksRequest {
            field: 42,
            ..request("session")
        },
        pb::SearchTasksRequest {
            detail: 0,
            ..request("session")
        },
    ] {
        assert_eq!(
            code(server.client.task().search_tasks(query).await.unwrap_err()),
            Some(Code::InvalidArgument)
        );
    }
    assert_eq!(
        code(
            server
                .client
                .task()
                .search_tasks(pb::SearchTasksRequest {
                    project_id: Some("ABS".into()),
                    ..request("session")
                })
                .await
                .unwrap_err()
        ),
        Some(Code::NotFound)
    );
    server.finish().await
}

#[tokio::test]
async fn cached_searches_observe_external_and_server_edits_immediately() -> anyhow::Result<()> {
    let server = fixture().await?;
    write(&server, 1, "First", "needle")?;
    let query = request("needle");
    assert_eq!(
        ids(&server.client.task().search_tasks(query.clone()).await?),
        ["FOO-0001"]
    );
    let source = write(&server, 2, "Needle winner", "second")?;
    let result = server.client.task().search_tasks(query.clone()).await?;
    assert_eq!(ids(&result), ["FOO-0002", "FOO-0001"]);
    assert_eq!(
        result.found[0].task.as_ref().unwrap().source.as_deref(),
        Some(source.as_str())
    );
    write(&server, 1, "First", "absent")?;
    assert_eq!(
        ids(&server.client.task().search_tasks(query.clone()).await?),
        ["FOO-0002"]
    );
    server
        .client
        .task()
        .backlog_task(pb::BacklogTaskRequest {
            id: "FOO-0002".into(),
        })
        .await?;
    let result = server.client.task().search_tasks(query.clone()).await?;
    assert_eq!(
        result.found[0].task.as_ref().unwrap().status,
        pb::TaskStatus::Backlog as i32
    );
    std::fs::remove_file(server.root.path().join("tasks/FOO-0002.md"))?;
    assert_eq!(server.client.task().search_tasks(query).await?.found, []);
    server.finish().await
}

#[tokio::test]
async fn large_search_results_cross_message_boundaries_without_losing_order_or_source()
-> anyhow::Result<()> {
    let server = fixture().await?;
    let body = "Search needle.\n".repeat(600);
    for number in 1..=405 {
        write(&server, number, "Needle", &body)?;
    }
    let query = pb::SearchTasksRequest {
        limit: Some(405),
        ..request("needle")
    };
    let result = server.client.task().search_tasks(query).await?;
    assert_eq!(result.found.len(), 405);
    assert_eq!(ids(&result)[0], "FOO-0405");
    assert_eq!(ids(&result)[404], "FOO-0001");
    for found in result.found {
        assert!(
            found
                .task
                .unwrap()
                .source
                .unwrap()
                .ends_with(&format!("{body}\n"))
        );
    }
    server.finish().await
}

#[tokio::test]
async fn group_searches_filter_subtrees_before_ranking_and_counting() -> anyhow::Result<()> {
    let server = fixture().await?;
    create_grouped(&server, "Parent", "needle", Some("release_prep")).await?;
    create_grouped(&server, "Child", "needle", Some("release_prep/docs")).await?;
    create_grouped(&server, "Needle sibling", "needle", Some("other")).await?;
    create_grouped(&server, "Needle ungrouped", "needle", None).await?;
    let tasks = server.client.task();
    let query = pb::SearchTasksRequest {
        group: Some("release_prep".into()),
        limit: Some(1),
        ..request("needle")
    };
    let found = tasks.search_tasks(query.clone()).await?;
    assert_eq!(ids(&found), ["FOO-0002"]);
    assert_eq!(found.hidden, 1);
    assert_eq!(
        found.found[0].task.as_ref().unwrap().group.as_deref(),
        Some("release_prep/docs")
    );
    for group in ["docs", "release_prep/docs"] {
        let found = tasks
            .search_tasks(pb::SearchTasksRequest {
                group: Some(group.into()),
                ..query.clone()
            })
            .await?;
        assert_eq!(ids(&found), ["FOO-0002"]);
        assert_eq!(found.hidden, 0);
    }
    let claim = claim_task(&server, "FOO-0001").await?;
    let running = tasks
        .search_tasks(pb::SearchTasksRequest {
            claimed: true,
            ..query.clone()
        })
        .await?;
    assert_eq!(ids(&running), ["FOO-0001"]);
    assert_eq!(running.hidden, 0);
    drop(claim);
    for (group, expected) in [
        ("missing", Code::NotFound),
        ("other/docs", Code::FailedPrecondition),
        ("release_prep//docs", Code::InvalidArgument),
    ] {
        assert_eq!(
            code(
                tasks
                    .search_tasks(pb::SearchTasksRequest {
                        group: Some(group.into()),
                        ..query.clone()
                    })
                    .await
                    .unwrap_err()
            ),
            Some(expected)
        );
    }
    assert_eq!(
        code(
            tasks
                .search_tasks(pb::SearchTasksRequest {
                    project_id: None,
                    ..query.clone()
                })
                .await
                .unwrap_err()
        ),
        Some(Code::InvalidArgument)
    );
    assert_eq!(
        code(
            tasks
                .list_tasks(pb::ListTasksRequest {
                    project_id: Some("FOO".into()),
                    group: Some("other/docs".into()),
                    detail: pb::ListDetail::Summary as i32,
                    ..Default::default()
                })
                .await
                .unwrap_err()
        ),
        Some(Code::FailedPrecondition)
    );
    tasks
        .update_task(pb::UpdateTaskRequest {
            id: "FOO-0002".into(),
            group: Some(pb::StringPatchField {
                operation: Some(pb::string_patch_field::Operation::Clear(pb::ClearField {})),
            }),
            ..Default::default()
        })
        .await?;
    let empty = tasks
        .search_tasks(pb::SearchTasksRequest {
            group: Some("docs".into()),
            ..query
        })
        .await?;
    assert_eq!(empty.found, []);
    assert_eq!(empty.hidden, 0);
    server.finish().await
}

#[tokio::test]
async fn group_searches_observe_external_edits_and_membership_changes_immediately()
-> anyhow::Result<()> {
    let server = fixture().await?;
    create_grouped(&server, "First", "absent", Some("release_prep/docs")).await?;
    let tasks = server.client.task();
    tasks
        .complete_task(pb::CompleteTaskRequest {
            id: "FOO-0001".into(),
            ..Default::default()
        })
        .await?;
    let query = pb::SearchTasksRequest {
        group: Some("release_prep".into()),
        status: Some(pb::TaskStatusFilter::Active as i32),
        ..request("needle")
    };
    assert_eq!(tasks.search_tasks(query.clone()).await?.found, []);
    tasks
        .list_tasks(pb::ListTasksRequest {
            project_id: Some("FOO".into()),
            status: Some(pb::TaskStatusFilter::All as i32),
            detail: pb::ListDetail::Summary as i32,
            ..Default::default()
        })
        .await?;
    // Reopen the completed task by editing it where it was filed.
    let source = write_in(&server, "tasks/done", 1, "First", "fresh needle")?;
    let found = tasks.search_tasks(query.clone()).await?;
    assert_eq!(ids(&found), ["FOO-0001"]);
    let task = found.found[0].task.as_ref().unwrap();
    assert_eq!(task.source.as_deref(), Some(source.as_str()));
    assert_eq!(task.status, pb::TaskStatus::Active as i32);
    assert_eq!(task.group.as_deref(), Some("release_prep/docs"));
    tasks
        .update_task(pb::UpdateTaskRequest {
            id: "FOO-0001".into(),
            group: Some(pb::StringPatchField {
                operation: Some(pb::string_patch_field::Operation::Set("other".into())),
            }),
            ..Default::default()
        })
        .await?;
    assert_eq!(tasks.search_tasks(query.clone()).await?.found, []);
    let found = tasks
        .search_tasks(pb::SearchTasksRequest {
            group: Some("other".into()),
            ..query
        })
        .await?;
    assert_eq!(ids(&found), ["FOO-0001"]);
    assert_eq!(
        found.found[0].task.as_ref().unwrap().group.as_deref(),
        Some("other")
    );
    server.finish().await
}
