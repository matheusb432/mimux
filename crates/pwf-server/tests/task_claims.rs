//! Live task claims through a real listener: grants, holders, takeover, and release.

use std::time::Duration;

use pwf_client::{
    ClientError, Status,
    pb::{self, claim_task_response::Event},
    task::TaskClaimStream,
};
use tonic::Code;

#[allow(dead_code)]
#[path = "support/server.rs"]
mod server;

use server::TestServer;

const TEST_TIMEOUT: Duration = Duration::from_secs(5);

async fn add_project_and_task(server: &TestServer) -> anyhow::Result<()> {
    let tasks = server.root.path().join("notes").join("foo");
    std::fs::create_dir_all(&tasks)?;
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
    server
        .client
        .task()
        .create_task(pb::CreateTaskRequest {
            project_id: "FOO".into(),
            content: Some(pb::create_task_request::Content::Shorthand(
                "claimed work".into(),
            )),
            ..Default::default()
        })
        .await?;
    Ok(())
}

fn claim(agent: &str, takeover: bool, session_id: Option<&str>) -> pb::ClaimTaskRequest {
    pb::ClaimTaskRequest {
        task_id: "foo1".into(),
        agent: agent.into(),
        takeover,
        session_id: session_id.map(Into::into),
        conversation_id: None,
    }
}

async fn next_event(stream: &mut TaskClaimStream) -> anyhow::Result<Option<Event>> {
    Ok(tokio::time::timeout(TEST_TIMEOUT, stream.next())
        .await??
        .and_then(|response| response.event))
}

async fn claimed_agents(server: &TestServer) -> anyhow::Result<Vec<String>> {
    Ok(server
        .client
        .task()
        .list_task_claims()
        .await?
        .claims
        .into_iter()
        .map(|claim| claim.agent)
        .collect())
}

/// Waits for the server to observe a closed claim stream.
async fn wait_until_unclaimed(server: &TestServer) -> anyhow::Result<()> {
    tokio::time::timeout(TEST_TIMEOUT, async {
        while !claimed_agents(server).await?.is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        anyhow::Ok(())
    })
    .await?
}

fn status(error: ClientError) -> Status {
    match error {
        ClientError::Rpc(status)
        | ClientError::Unanswered(status)
        | ClientError::OutcomeUnknown { status, .. } => status,
        other => Status::internal(other.to_string()),
    }
}

fn listed_ids(result: &pb::ListTasksResponse) -> Vec<&str> {
    result.tasks.iter().map(|task| task.id.as_str()).collect()
}

#[tokio::test]
async fn a_claim_is_exclusive_visible_and_released_when_its_stream_closes() -> anyhow::Result<()> {
    let server = TestServer::start(TEST_TIMEOUT).await?;
    add_project_and_task(&server).await?;
    let laptop = server.client_from_box("laptop").await?;

    let mut held = laptop
        .task()
        .claim_task(pb::ClaimTaskRequest {
            conversation_id: Some("conversation-1".into()),
            ..claim("claude", false, None)
        })
        .await?;
    let Some(Event::Granted(granted)) = next_event(&mut held).await? else {
        anyhow::bail!("the first claim was not granted");
    };
    assert_eq!(
        (
            granted.task_id.as_str(),
            granted.box_name.as_deref(),
            granted.conversation_id.as_deref()
        ),
        ("FOO-0001", Some("laptop"), Some("conversation-1"))
    );

    let mut refused = server
        .client
        .task()
        .claim_task(claim("codex", false, None))
        .await?;
    assert!(matches!(
        next_event(&mut refused).await?,
        Some(Event::Held(holder)) if holder.agent == "claude"
    ));
    assert_eq!(next_event(&mut refused).await?, None);

    let record = server
        .client
        .task()
        .get_task_record(pb::GetTaskRecordRequest {
            id: "FOO-0001".into(),
        })
        .await?;
    assert_eq!(
        record
            .claim
            .map(|claim| (claim.agent, claim.conversation_id)),
        Some(("claude".to_string(), Some("conversation-1".to_string())))
    );
    let inspection = server
        .client
        .task()
        .get_task_inspection(pb::GetTaskInspectionRequest {
            id: "FOO-0001".to_string(),
            include_body: false,
        })
        .await?;
    assert_eq!(
        inspection
            .claim
            .map(|claim| claim.claimant.agent.to_string())
            .as_deref(),
        Some("claude")
    );
    let listed = server
        .client
        .task()
        .list_tasks(pb::ListTasksRequest {
            claimed: true,
            detail: pb::ListDetail::Summary as i32,
            folding: pb::TaskListFolding::Flat as i32,
            ..Default::default()
        })
        .await?;
    assert_eq!(listed.tasks.len(), 1);
    assert_eq!(
        listed.tasks[0]
            .claim
            .as_ref()
            .map(|claim| claim.agent.as_str()),
        Some("claude")
    );

    drop(held);
    wait_until_unclaimed(&server).await?;
    let listed = server
        .client
        .task()
        .list_tasks(pb::ListTasksRequest {
            claimed: true,
            detail: pb::ListDetail::Summary as i32,
            folding: pb::TaskListFolding::Flat as i32,
            ..Default::default()
        })
        .await?;
    assert_eq!(listed.tasks, Vec::new());
    server.finish().await
}

#[tokio::test]
async fn default_lists_prioritize_running_then_active_before_capping_and_pagination()
-> anyhow::Result<()> {
    let server = TestServer::start(TEST_TIMEOUT).await?;
    add_project_and_task(&server).await?;
    let tasks = server.client.task();
    for number in 2..=12 {
        tasks
            .create_task(pb::CreateTaskRequest {
                project_id: "FOO".into(),
                content: Some(pb::create_task_request::Content::Shorthand(format!(
                    "Task {number} / Body"
                ))),
                ..Default::default()
            })
            .await?;
    }
    tasks
        .backlog_task(pb::BacklogTaskRequest {
            id: "FOO-0003".into(),
        })
        .await?;
    tasks
        .complete_task(pb::CompleteTaskRequest {
            id: "FOO-0012".into(),
            ..Default::default()
        })
        .await?;
    let mut held = Vec::new();
    for task_id in ["FOO-0001", "FOO-0009"] {
        let mut stream = tasks
            .claim_task(pb::ClaimTaskRequest {
                task_id: task_id.into(),
                ..claim("claude", false, None)
            })
            .await?;
        assert!(matches!(
            next_event(&mut stream).await?,
            Some(Event::Granted(_))
        ));
        held.push(stream);
    }
    let query = pb::ListTasksRequest {
        all: true,
        number: Some(4),
        page_size: 2,
        detail: pb::ListDetail::Preview as i32,
        folding: pb::TaskListFolding::Flat as i32,
        ..Default::default()
    };
    let first = tasks.list_tasks(query.clone()).await?;
    assert_eq!(listed_ids(&first), ["FOO-0009", "FOO-0001"]);
    assert_eq!(first.hidden, 8);
    assert!(first.tasks.iter().all(|task| task.claim.is_some()));
    let order = Some(pb::OrderSpec {
        field: pb::OrderField::Id as i32,
        direction: pb::OrderDirection::Desc as i32,
    });
    let explicit = tasks
        .list_tasks(pb::ListTasksRequest {
            order,
            ..query.clone()
        })
        .await?;
    assert_eq!(listed_ids(&explicit), ["FOO-0012", "FOO-0011"]);
    let error = tasks
        .list_tasks(pb::ListTasksRequest {
            order,
            page_token: first.next_page_token.clone(),
            ..query.clone()
        })
        .await
        .unwrap_err();
    assert_eq!(status(error).code(), Code::InvalidArgument);

    let filtered = tasks
        .list_tasks(pb::ListTasksRequest {
            status: Some(pb::TaskStatusFilter::Backlog as i32),
            ..query.clone()
        })
        .await?;
    assert_eq!(listed_ids(&filtered), ["FOO-0003"]);
    std::fs::write(
        server.root.path().join("config.toml"),
        "default_sort_order = 'id:asc'\n",
    )?;
    let configured = tasks.list_tasks(query.clone()).await?;
    assert_eq!(listed_ids(&configured), ["FOO-0001", "FOO-0009"]);
    std::fs::write(server.root.path().join("config.toml"), "")?;

    drop(held);
    wait_until_unclaimed(&server).await?;
    assert!(first.next_page_token.is_some());
    let second = tasks
        .list_tasks(pb::ListTasksRequest {
            page_token: first.next_page_token,
            ..query.clone()
        })
        .await?;
    assert_eq!(listed_ids(&second), ["FOO-0011", "FOO-0010"]);
    assert_eq!(second.hidden, 8);
    assert!(second.next_page_token.is_none());
    let refreshed = tasks.list_tasks(query).await?;
    assert_eq!(listed_ids(&refreshed), ["FOO-0011", "FOO-0010"]);
    server.finish().await
}

#[tokio::test]
async fn takeover_notifies_the_replaced_holder_except_within_one_session() -> anyhow::Result<()> {
    let server = TestServer::start(TEST_TIMEOUT).await?;
    add_project_and_task(&server).await?;
    let tasks = server.client.task();

    let mut first = tasks.claim_task(claim("claude", false, Some("s1"))).await?;
    assert!(matches!(
        next_event(&mut first).await?,
        Some(Event::Granted(_))
    ));
    let mut nested = tasks.claim_task(claim("codex", true, Some("s1"))).await?;
    assert!(matches!(
        next_event(&mut nested).await?,
        Some(Event::Held(holder)) if holder.agent == "claude"
    ));

    let mut second = tasks.claim_task(claim("codex", true, None)).await?;
    assert!(matches!(
        next_event(&mut second).await?,
        Some(Event::Granted(_))
    ));
    let Some(Event::Released(released)) = next_event(&mut first).await? else {
        anyhow::bail!("the replaced holder was not notified");
    };
    assert_eq!(
        released.reason,
        pb::TaskClaimReleaseReason::TakenOver as i32
    );
    assert_eq!(
        released.holder.map(|holder| holder.agent).as_deref(),
        Some("codex")
    );
    assert_eq!(next_event(&mut first).await?, None);
    drop(first);
    assert_eq!(claimed_agents(&server).await?, ["codex"]);
    server.finish().await
}

#[tokio::test]
async fn completing_a_task_releases_its_claim_and_closed_tasks_reject_claims() -> anyhow::Result<()>
{
    let server = TestServer::start(TEST_TIMEOUT).await?;
    add_project_and_task(&server).await?;
    let tasks = server.client.task();

    let mut held = tasks.claim_task(claim("claude", false, None)).await?;
    assert!(matches!(
        next_event(&mut held).await?,
        Some(Event::Granted(_))
    ));
    tasks
        .complete_task(pb::CompleteTaskRequest {
            id: "FOO-0001".into(),
            ..Default::default()
        })
        .await?;
    assert!(matches!(
        next_event(&mut held).await?,
        Some(Event::Released(released))
            if released.reason == pb::TaskClaimReleaseReason::TaskClosed as i32
    ));
    assert_eq!(claimed_agents(&server).await?, Vec::<String>::new());

    let rejected = tasks
        .claim_task(claim("claude", false, None))
        .await
        .err()
        .map(status);
    assert_eq!(
        rejected.map(|status| status.code()),
        Some(Code::FailedPrecondition)
    );
    let invalid = tasks
        .claim_task(claim("two words", false, None))
        .await
        .err()
        .map(status);
    assert_eq!(
        invalid.map(|status| status.code()),
        Some(Code::InvalidArgument)
    );
    server.finish().await
}

#[tokio::test]
async fn shutdown_ends_open_claim_streams_within_the_grace_period() -> anyhow::Result<()> {
    let mut server = TestServer::start(TEST_TIMEOUT).await?;
    add_project_and_task(&server).await?;
    let mut held = server
        .client
        .task()
        .claim_task(claim("claude", false, None))
        .await?;
    assert!(matches!(
        next_event(&mut held).await?,
        Some(Event::Granted(_))
    ));

    server.begin_shutdown()?;
    assert!(matches!(
        next_event(&mut held).await?,
        Some(Event::Released(released))
            if released.reason == pb::TaskClaimReleaseReason::ServerStopping as i32
    ));
    server.finish().await
}

#[tokio::test]
async fn closing_a_task_by_editing_its_file_releases_the_claim() -> anyhow::Result<()> {
    let server = TestServer::start(TEST_TIMEOUT).await?;
    add_project_and_task(&server).await?;
    let mut held = server
        .client
        .task()
        .claim_task(claim("claude", false, None))
        .await?;
    assert!(matches!(
        next_event(&mut held).await?,
        Some(Event::Granted(_))
    ));

    let path = server.root.path().join("notes/foo/FOO-0001.md");
    let content = std::fs::read_to_string(&path)?;
    std::fs::write(&path, content.replace("status: active", "status: done"))?;
    assert!(matches!(
        next_event(&mut held).await?,
        Some(Event::Released(released))
            if released.reason == pb::TaskClaimReleaseReason::TaskClosed as i32
    ));
    server.finish().await
}
