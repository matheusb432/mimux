use std::{fs, time::Duration};

use anyhow::Context as _;
use pwf_application::{project::get_project, task::complete_task};
use pwf_infra::{project_catalogue_fake::FakeProjectCatalogue, user_settings::TomlSettingsStore};
use pwf_models::project::{HomeDirectory, ProjectId};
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
    let database = root.path().join("pwf.sqlite3");
    crate::state::migrate_test_database(&database).await?;
    let state = AppState::with_test_catalogue(
        pwf_infra::database::build_pool(&database).await?,
        HomeDirectory::new(root.path().to_path_buf()),
        TomlSettingsStore::new(Some(root.path().join("config.toml"))),
        crate::state::standalone_fleet(),
    );
    let directory = root.path().join("tasks");
    fs::create_dir(&directory)?;
    FakeProjectCatalogue::insert_tracked(
        &state.pool,
        "FOO",
        "foo",
        directory
            .to_str()
            .context("task directory is not Unicode")?,
        false,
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
