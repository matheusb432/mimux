use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use anyhow::Context as _;
use pwf_application::{project::get_project, task::complete_task};
use pwf_infra::project_catalogue_fake::FakeProjectCatalogue;
use pwf_models::project::ProjectId;
use pwf_wire::{
    change::TaskChangeKind,
    pb::{self, task_service_server::TaskService as _},
    project::{GetProject, ProjectStatusFilter},
    task::CompleteTask,
};
use tonic::Request;

use super::TaskGrpcService;
use crate::{
    AppState,
    task_changes::{self, Attribution},
};

#[tokio::test]
async fn claims_wait_for_task_mutations_and_revalidate_the_resulting_status() -> anyhow::Result<()>
{
    let root = tempfile::tempdir()?;
    let state = crate::state::test_state(root.path()).await?;
    let directory = root.path().join("tasks");
    fs::create_dir(&directory)?;
    FakeProjectCatalogue::insert_tracked(
        &state.pool,
        "FOO",
        "foo",
        directory
            .to_str()
            .context("task directory is not Unicode")?,
        pwf_models::project::ProjectStatus::Active,
    )
    .await?;
    fs::write(
        directory.join("FOO-0001.md"),
        "---\nid: FOO-0001\ntitle: Claimed work\nstatus: active\n---\n\nTask body.\n",
    )?;
    get_project::execute(
        GetProject::new(ProjectId::try_new("FOO")?, ProjectStatusFilter::ActiveOnly),
        &state.projects,
    )
    .await?;
    tokio::task::yield_now().await;

    let mutation_guard = state.mutations.lock().await;
    let service = TaskGrpcService::new(state.clone());
    let claim = service.claim_task(Request::new(pb::ClaimTaskRequest {
        task_id: "FOO-0001".into(),
        agent: "codex".into(),
        takeover: false,
        session_id: None,
        conversation_id: None,
    }));
    tokio::pin!(claim);
    let first_poll =
        std::future::poll_fn(|context| std::task::Poll::Ready(claim.as_mut().poll(context))).await;
    assert!(
        first_poll.is_pending(),
        "claim returned while a task mutation held the guard: {:?}",
        state.task_claims.list()
    );

    let completed = complete_task::execute(
        &CompleteTask {
            id: "FOO-0001".parse()?,
            expected_revision: None,
            report: None,
            commits: None,
        },
        &state.store,
        &state.projects,
        &state.clock,
    )
    .await?;
    task_changes::record(
        &state,
        completed.task.as_ref(),
        TaskChangeKind::Updated,
        Attribution::from_box(None),
    )
    .await;
    drop(mutation_guard);

    let rejected = tokio::time::timeout(Duration::from_secs(5), claim)
        .await?
        .err()
        .context("claim was granted after the task completed")?;
    assert_eq!(rejected.code(), tonic::Code::FailedPrecondition);
    assert_eq!(state.task_claims.list(), []);
    state.pool.close().await;
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn task_lists_read_task_files_off_the_runtime() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let (state, pipe) = state_with_a_blocking_task_file(root.path()).await?;
    let service = TaskGrpcService::new(state.clone());
    let list = async move {
        service
            .list_tasks(Request::new(pb::ListTasksRequest {
                project_id: Some("FOO".into()),
                detail: pb::ListDetail::Summary as i32,
                folding: pb::TaskListFolding::Flat as i32,
                ..Default::default()
            }))
            .await
            .map(drop)
    };
    assert!(
        runtime_stays_free_during(pipe, list).await?,
        "listing tasks blocked the runtime while it read a task file"
    );
    state.pool.close().await;
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn task_searches_read_task_files_off_the_runtime() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let (state, pipe) = state_with_a_blocking_task_file(root.path()).await?;
    let service = TaskGrpcService::new(state.clone());
    let search = async move {
        service
            .search_tasks(Request::new(pb::SearchTasksRequest {
                text: "work".into(),
                field: pb::TaskSearchField::All as i32,
                project_id: Some("FOO".into()),
                detail: pb::ListDetail::Detailed as i32,
                ..Default::default()
            }))
            .await
            .map(drop)
    };
    assert!(
        runtime_stays_free_during(pipe, search).await?,
        "searching tasks blocked the runtime while it read a task file"
    );
    state.pool.close().await;
    Ok(())
}

/// Composes the module over project FOO, whose task directory holds a named pipe as a task file:
/// reading it waits until something opens it for writing.
#[cfg(unix)]
async fn state_with_a_blocking_task_file(root: &Path) -> anyhow::Result<(AppState, PathBuf)> {
    let state = crate::state::test_state(root).await?;
    let directory = root.join("tasks");
    fs::create_dir(&directory)?;
    FakeProjectCatalogue::insert_tracked(
        &state.pool,
        "FOO",
        "foo",
        directory
            .to_str()
            .context("task directory is not Unicode")?,
        pwf_models::project::ProjectStatus::Active,
    )
    .await?;
    let pipe = directory.join("FOO-0001.md");
    anyhow::ensure!(
        std::process::Command::new("mkfifo")
            .arg(&pipe)
            .status()?
            .success(),
        "mkfifo failed"
    );
    Ok((state, pipe))
}

/// Runs `request` beside a short timer on this test's only runtime thread, and reports whether the
/// timer fired while the named pipe still held the request's read. A thread releases the pipe
/// once the timer fires, or after a bound when the request holds the runtime thread itself.
#[cfg(unix)]
async fn runtime_stays_free_during(
    pipe: PathBuf,
    request: impl Future<Output = Result<(), tonic::Status>> + Send + 'static,
) -> anyhow::Result<bool> {
    const RELEASE_WAIT_MAX: Duration = Duration::from_secs(2);
    const RELEASING_MAX: Duration = Duration::from_secs(10);
    let (timer_fired, timer_signal) = std::sync::mpsc::channel::<()>();
    let request_finished = Arc::new(AtomicBool::new(false));
    let releaser = std::thread::spawn({
        let request_finished = Arc::clone(&request_finished);
        move || -> std::io::Result<bool> {
            let fired = timer_signal.recv_timeout(RELEASE_WAIT_MAX).is_ok();
            // Opening the pipe for reading and writing never waits for a peer; closing it again
            // ends a read that opened it meanwhile, and repeating it covers each later read.
            let releasing_since = Instant::now();
            while !request_finished.load(Ordering::SeqCst)
                && releasing_since.elapsed() < RELEASING_MAX
            {
                drop(fs::OpenOptions::new().read(true).write(true).open(&pipe)?);
                std::thread::sleep(Duration::from_millis(10));
            }
            Ok(fired)
        }
    });
    let request = tokio::spawn(request);
    tokio::time::sleep(Duration::from_millis(50)).await;
    let _ = timer_fired.send(());
    let finished = tokio::time::timeout(RELEASING_MAX, request).await;
    request_finished.store(true, Ordering::SeqCst);
    let fired = releaser
        .join()
        .map_err(|_| anyhow::anyhow!("the pipe releaser panicked"))??;
    // The pipe reads as an empty file, so the request's own outcome does not matter here.
    let _outcome = finished.context("the request outlived the pipe's release")??;
    Ok(fired)
}
