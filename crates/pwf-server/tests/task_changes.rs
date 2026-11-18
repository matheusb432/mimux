//! Request-ID replay, change recording, and change streams through a real listener.

use std::{convert::Infallible, path::PathBuf, time::Duration};

use anyhow::Context as _;
use pwf_client::{
    ClientError, Status,
    change::{TaskChangeKind, TaskChangeOrigin},
    confirmation::{Confirmation, ConfirmationPrompt},
    pb,
    task::{ChangeSeq, TaskChangeEvent},
};
use tonic::Code;

#[allow(dead_code)]
#[path = "support/server.rs"]
mod server;

use server::TestServer;

const TEST_TIMEOUT: Duration = Duration::from_secs(5);
/// Bounds a missing change without failing a correct run on a starved machine.
const CHANGE_WAIT_TIMEOUT: Duration = Duration::from_secs(30);

/// Sequence, task, kind, status, has revision, origin, box name, and request ID.
type ChangeRow = (
    i64,
    String,
    String,
    Option<String>,
    bool,
    String,
    Option<String>,
    Option<String>,
);

#[derive(Clone, Copy)]
struct Accept;

impl ConfirmationPrompt for Accept {
    type Error = Infallible;

    fn confirm(
        &self,
        _confirmation: &Confirmation,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        std::future::ready(Ok(true))
    }
}

async fn add_project(server: &TestServer) -> anyhow::Result<PathBuf> {
    let tasks = server.root.path().join("notes").join("foo");
    std::fs::create_dir_all(&tasks)?;
    server
        .client
        .project()
        .add_project(pb::AddProjectRequest {
            fields: Some(pb::ProjectFields {
                id: "FOO".into(),
                title: "foo".into(),
                source_kind: None,
                source_value: None,
                tasks_kind: "directory".into(),
                tasks_path: tasks.display().to_string(),
                obsidian_vault: None,
                snapshot_enabled: false,
            }),
        })
        .await?;
    Ok(tasks)
}

fn create(title: &str, request_id: Option<&str>) -> pb::CreateTaskRequest {
    pb::CreateTaskRequest {
        project_id: "FOO".into(),
        content: Some(pb::create_task_request::Content::Shorthand(title.into())),
        request_id: request_id.map(Into::into),
        ..Default::default()
    }
}

fn status(error: ClientError) -> Status {
    match error {
        ClientError::Rpc(status)
        | ClientError::Unanswered(status)
        | ClientError::OutcomeUnknown { status, .. } => status,
        other => Status::internal(other.to_string()),
    }
}

fn task_files(directory: &std::path::Path) -> anyhow::Result<usize> {
    Ok(std::fs::read_dir(directory)?
        .filter(|entry| {
            entry
                .as_ref()
                .is_ok_and(|entry| entry.path().extension().is_some_and(|ext| ext == "md"))
        })
        .count())
}

#[tokio::test]
async fn retried_request_ids_return_the_first_result_and_reject_other_inputs() -> anyhow::Result<()>
{
    let server = TestServer::start(TEST_TIMEOUT).await?;
    let directory = add_project(&server).await?;
    let tasks = server.client.task();

    let first = tasks
        .create_task(create("first task", Some("req-create")))
        .await?;
    let retried = tasks
        .create_task(create("first task", Some("req-create")))
        .await?;
    assert_eq!(first.id, "FOO-0001");
    assert_eq!(retried, first);
    let reused = tasks
        .create_task(create("another task", Some("req-create")))
        .await
        .unwrap_err();
    assert_eq!(status(reused).code(), Code::AlreadyExists);
    assert_eq!(
        tasks.create_task(create("second", None)).await?.id,
        "FOO-0002"
    );
    assert_eq!(task_files(&directory)?, 2);

    let append = pb::UpdateTaskRequest {
        id: first.id.clone(),
        content: Some(pb::TaskContentEdit {
            content: Some(pb::task_content_edit::Content::Append(pb::AppendTaskBody {
                title: None,
                body: "applied once".into(),
            })),
        }),
        request_id: Some("req-append".into()),
        ..Default::default()
    };
    let updated = tasks.update_task(append.clone()).await?;
    assert_eq!(tasks.update_task(append).await?, updated);
    let body = tasks
        .get_task_record(pb::GetTaskRecordRequest { id: first.id })
        .await?
        .record
        .map_or_default(|record| record.body);
    assert_eq!(body.matches("applied once").count(), 1, "{body}");
    server.finish().await
}

#[tokio::test]
async fn task_mutations_record_attributed_changes_in_commit_order() -> anyhow::Result<()> {
    let server = TestServer::start(TEST_TIMEOUT).await?;
    add_project(&server).await?;
    let laptop = server.client_from_box("laptop").await?.task();

    laptop
        .create_task(create("tracked task", Some("req-1")))
        .await?;
    laptop
        .complete_task(pb::CompleteTaskRequest {
            id: "FOO-0001".into(),
            ..Default::default()
        })
        .await?;
    server
        .client
        .task()
        .delete_task(
            pb::DeleteTaskStart {
                id: "FOO-0001".into(),
            },
            Accept,
        )
        .await
        .map_err(|error| anyhow::anyhow!("{error}"))?;

    let database = server.database().await?;
    let rows: Vec<ChangeRow> = sqlx::query_as(
        "SELECT seq, task_id, kind, status, revision IS NOT NULL, origin, box_name, request_id
            FROM task_changes ORDER BY seq",
    )
    .fetch_all(&database)
    .await?;
    let expected =
        |seq, kind: &str, status: &str, revision, box_name: Option<&str>, request: Option<&str>| {
            (
                seq,
                "FOO-0001".to_string(),
                kind.to_string(),
                Some(status.to_string()),
                revision,
                "request".to_string(),
                box_name.map(str::to_string),
                request.map(str::to_string),
            )
        };
    assert_eq!(
        rows,
        [
            expected(1, "created", "active", true, Some("laptop"), Some("req-1")),
            expected(2, "updated", "done", true, Some("laptop"), None),
            expected(3, "deleted", "done", false, None, None),
        ]
    );
    database.close().await;
    server.finish().await
}

async fn next_event(
    stream: &mut pwf_client::task::TaskChangeStream,
) -> anyhow::Result<TaskChangeEvent> {
    tokio::time::timeout(CHANGE_WAIT_TIMEOUT, stream.next())
        .await??
        .ok_or_else(|| anyhow::anyhow!("change stream ended"))
}

/// Expects the next batch to hold exactly one file-origin change.
async fn file_change(
    stream: &mut pwf_client::task::TaskChangeStream,
) -> anyhow::Result<(String, TaskChangeKind, Option<pwf_models::task::TaskStatus>)> {
    let changes = next_changes(stream).await?;
    let [change] = changes.as_slice() else {
        anyhow::bail!("expected one change, got {changes:?}");
    };
    assert_eq!(change.origin, TaskChangeOrigin::File, "{change:?}");
    Ok((change.task_id.to_string(), change.kind, change.status))
}

/// Finds a task's file by its frontmatter ID, since server-written names follow the title.
fn task_file_path(directory: &std::path::Path, id: &str) -> anyhow::Result<std::path::PathBuf> {
    std::fs::read_dir(directory)?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| {
            std::fs::read_to_string(path)
                .is_ok_and(|source| source.contains(&format!("id: {id}\n")))
        })
        .ok_or_else(|| anyhow::anyhow!("task file for {id} is missing"))
}

/// Skips heartbeats until changes arrive, failing after one overall deadline.
async fn next_changes(
    stream: &mut pwf_client::task::TaskChangeStream,
) -> anyhow::Result<Vec<pwf_client::task::TaskChange>> {
    tokio::time::timeout(CHANGE_WAIT_TIMEOUT, async {
        loop {
            match stream.next().await? {
                Some(TaskChangeEvent::Changes(changes)) => return Ok(changes),
                Some(TaskChangeEvent::Heartbeat { .. }) => {}
                None => anyhow::bail!("change stream ended"),
            }
        }
    })
    .await?
}

#[tokio::test]
async fn watch_replays_after_a_cursor_then_streams_live_changes_and_heartbeats()
-> anyhow::Result<()> {
    let server = TestServer::start_with(TEST_TIMEOUT, |state| {
        state.with_task_change_heartbeat(Duration::from_millis(100))
    })
    .await?;
    add_project(&server).await?;
    let tasks = server.client.task();
    tasks.create_task(create("first", None)).await?;
    tasks.create_task(create("second", None)).await?;

    let mut replayed = tasks.watch_task_changes(Some(ChangeSeq::new(1))).await?;
    let replay = next_changes(&mut replayed).await?;
    assert_eq!(replay.len(), 1, "{replay:?}");
    assert_eq!(replay[0].seq, ChangeSeq::new(2));
    assert_eq!(replay[0].task_id.as_ref(), "FOO-0002");
    assert_eq!(replay[0].kind, TaskChangeKind::Created);
    assert_eq!(
        next_event(&mut replayed).await?,
        TaskChangeEvent::Heartbeat {
            through: ChangeSeq::new(2)
        }
    );

    let mut from_head = tasks.watch_task_changes(None).await?;
    assert_eq!(
        next_event(&mut from_head).await?,
        TaskChangeEvent::Heartbeat {
            through: ChangeSeq::new(2)
        }
    );
    server
        .client_from_box("laptop")
        .await?
        .task()
        .update_task(pb::UpdateTaskRequest {
            id: "FOO-0001".into(),
            content: Some(pb::TaskContentEdit {
                content: Some(pb::task_content_edit::Content::Title("renamed".into())),
            }),
            ..Default::default()
        })
        .await?;
    for stream in [&mut replayed, &mut from_head] {
        let mut live = next_changes(stream).await?;
        assert_eq!(live.len(), 1, "{live:?}");
        let live = live.remove(0);
        assert_eq!(live.seq, ChangeSeq::new(3));
        assert_eq!(live.task_id.as_ref(), "FOO-0001");
        assert_eq!(live.kind, TaskChangeKind::Updated);
        assert!(matches!(
            live.origin,
            TaskChangeOrigin::Request { box_name: Some(ref name), .. } if name.as_ref() == "laptop"
        ));
        assert_eq!(
            next_event(stream).await?,
            TaskChangeEvent::Heartbeat {
                through: ChangeSeq::new(3)
            }
        );
    }
    server.finish().await
}

#[tokio::test]
async fn watch_rejects_future_and_pruned_cursors_with_out_of_range() -> anyhow::Result<()> {
    let server = TestServer::start(TEST_TIMEOUT).await?;
    add_project(&server).await?;
    let tasks = server.client.task();
    for cursor in [None, Some(ChangeSeq::BEFORE_FIRST)] {
        assert!(tasks.watch_task_changes(cursor).await.is_ok());
    }
    assert!(
        tasks
            .watch_task_changes(Some(ChangeSeq::new(1)))
            .await
            .err()
            .is_some_and(|error| error.is_out_of_range())
    );
    tasks.create_task(create("first", None)).await?;
    let database = server.database().await?;
    sqlx::query("UPDATE task_changes SET recorded_at = '2020-01-01T00:00:00.000Z'")
        .execute(&database)
        .await?;
    database.close().await;
    tasks.create_task(create("second", None)).await?;

    assert!(
        tasks
            .watch_task_changes(Some(ChangeSeq::BEFORE_FIRST))
            .await
            .err()
            .is_some_and(|error| error.is_out_of_range())
    );
    assert!(
        tasks
            .watch_task_changes(Some(ChangeSeq::new(1)))
            .await
            .is_ok()
    );
    server.finish().await
}

#[tokio::test]
async fn replay_spanning_several_pages_arrives_in_order_and_batched() -> anyhow::Result<()> {
    const CHANGES: u64 = 600;
    let server = TestServer::start(TEST_TIMEOUT).await?;
    let database = server.database().await?;
    let mut transaction = database.begin().await?;
    for number in 1..=CHANGES {
        sqlx::query(
            "INSERT INTO task_changes (task_id, kind, origin) VALUES (?, 'updated', 'file')",
        )
        .bind(format!("FOO-{number:04}"))
        .execute(&mut *transaction)
        .await?;
    }
    transaction.commit().await?;
    database.close().await;

    let mut stream = server
        .client
        .task()
        .watch_task_changes(Some(ChangeSeq::BEFORE_FIRST))
        .await?;
    let mut delivered = Vec::new();
    let mut batches = 0;
    while delivered.len() < usize::try_from(CHANGES)? {
        delivered.extend(
            next_changes(&mut stream)
                .await?
                .into_iter()
                .map(|change| change.seq.get()),
        );
        batches += 1;
    }
    assert_eq!(delivered, (1..=CHANGES).collect::<Vec<_>>());
    assert_eq!(batches, 3);
    assert_eq!(
        next_event(&mut stream).await?,
        TaskChangeEvent::Heartbeat {
            through: ChangeSeq::new(CHANGES)
        }
    );
    server.finish().await
}

#[tokio::test]
async fn shutdown_ends_open_watch_streams_within_the_grace_period() -> anyhow::Result<()> {
    let mut server = TestServer::start(Duration::from_secs(30)).await?;
    let mut stream = server.client.task().watch_task_changes(None).await?;
    assert!(matches!(
        next_event(&mut stream).await?,
        TaskChangeEvent::Heartbeat { .. }
    ));
    server.begin_shutdown()?;
    let ended = tokio::time::timeout(TEST_TIMEOUT, stream.next()).await?;
    assert!(ended.is_err() || matches!(ended, Ok(None)), "{ended:?}");
    tokio::time::timeout(
        TEST_TIMEOUT,
        server.wait_for(pwf_server::ServerState::Stopped),
    )
    .await??;
    server.finish().await
}

#[tokio::test]
async fn manual_task_file_edits_reach_watchers_without_duplicating_server_writes()
-> anyhow::Result<()> {
    let server = TestServer::start_with(TEST_TIMEOUT, |state| {
        state.with_task_change_heartbeat(Duration::from_millis(200))
    })
    .await?;
    let directory = add_project(&server).await?;
    let tasks = server.client.task();
    tasks.create_task(create("server task", None)).await?;
    let mut stream = tasks.watch_task_changes(None).await?;
    assert!(matches!(
        next_event(&mut stream).await.context("initial heartbeat")?,
        TaskChangeEvent::Heartbeat { .. }
    ));

    // A logged task's edit is reported whether the watcher sees it or its first observation
    // compares the file with the log, so once it arrives later files cannot join the baseline.
    let server_file = task_file_path(&directory, "FOO-0001")?;
    let source = std::fs::read_to_string(&server_file)?;
    std::fs::write(&server_file, format!("{source}\nedited by hand\n"))?;
    assert_eq!(
        file_change(&mut stream).await.context("probe edit")?,
        (
            "FOO-0001".into(),
            TaskChangeKind::Updated,
            Some(pwf_models::task::TaskStatus::Active)
        )
    );

    let manual = directory.join("manual.md");
    std::fs::write(
        &manual,
        "---\nid: FOO-0002\ntitle: \"written in an editor\"\nstatus: backlog\n---\n\nbody\n",
    )?;
    assert_eq!(
        file_change(&mut stream).await.context("manual creation")?,
        (
            "FOO-0002".into(),
            TaskChangeKind::Created,
            Some(pwf_models::task::TaskStatus::Backlog)
        )
    );

    tasks
        .update_task(pb::UpdateTaskRequest {
            id: "FOO-0001".into(),
            content: Some(pb::TaskContentEdit {
                content: Some(pb::task_content_edit::Content::Title(
                    "edited by request".into(),
                )),
            }),
            ..Default::default()
        })
        .await?;
    let requested = next_changes(&mut stream)
        .await
        .context("requested update")?;
    assert_eq!(requested.len(), 1);
    assert!(matches!(
        requested[0].origin,
        TaskChangeOrigin::Request { .. }
    ));
    // A duplicated server write would arrive before the deletion.
    std::fs::remove_file(&manual)?;
    assert_eq!(
        file_change(&mut stream).await.context("manual deletion")?,
        (
            "FOO-0002".into(),
            TaskChangeKind::Deleted,
            Some(pwf_models::task::TaskStatus::Backlog)
        )
    );
    server.finish().await
}

#[tokio::test]
async fn relocating_task_files_reports_no_changes_and_follows_the_new_directory()
-> anyhow::Result<()> {
    let server = TestServer::start_with(TEST_TIMEOUT, |state| {
        state.with_task_change_heartbeat(Duration::from_millis(150))
    })
    .await?;
    add_project(&server).await?;
    let tasks = server.client.task();
    tasks.create_task(create("first", None)).await?;
    tasks.create_task(create("second", None)).await?;
    let mut stream = tasks.watch_task_changes(None).await?;
    assert!(matches!(
        next_event(&mut stream).await.context("initial heartbeat")?,
        TaskChangeEvent::Heartbeat { .. }
    ));

    let destination = server.root.path().join("vault").join("games").join("foo");
    server
        .client
        .project()
        .rename_project(pb::RenameProjectRequest {
            current_id: "FOO".into(),
            fields: Some(pb::ProjectFields {
                id: "FOO".into(),
                title: "foo".into(),
                source_kind: None,
                source_value: None,
                tasks_kind: "directory".into(),
                tasks_path: destination.display().to_string(),
                obsidian_vault: None,
                snapshot_enabled: false,
            }),
        })
        .await?;
    // The hand edit must be the first change: anything the relocation reported arrives before
    // it, and once it arrives the new directory is watched and observed.
    let moved = task_file_path(&destination, "FOO-0001")?;
    let source = std::fs::read_to_string(&moved)?;
    std::fs::write(&moved, format!("{source}\nedited after the move\n"))?;
    assert_eq!(
        file_change(&mut stream)
            .await
            .context("probe edit after the move")?,
        (
            "FOO-0001".into(),
            TaskChangeKind::Updated,
            Some(pwf_models::task::TaskStatus::Active)
        )
    );

    std::fs::write(
        destination.join("manual.md"),
        "---\nid: FOO-0003\nstatus: active\n---\n\nwritten after the move\n",
    )?;
    let changes = next_changes(&mut stream)
        .await
        .context("creation after the move")?;
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert_eq!(changes[0].task_id.as_ref(), "FOO-0003");
    assert_eq!(changes[0].kind, TaskChangeKind::Created);
    assert_eq!(changes[0].origin, TaskChangeOrigin::File);
    server.finish().await
}
