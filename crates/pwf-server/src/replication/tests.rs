use std::{
    future::Future,
    pin::Pin,
    task::Poll,
    time::{Duration, Instant},
};

use anyhow::Context as _;
use pwf_application::ports::{project_store::ProjectStore as _, replica_store::ReplicaStore as _};
use pwf_infra::user_settings::TomlSettingsStore;
use pwf_models::project::{HomeDirectory, ProjectId};
use pwf_wire::{
    pb::watch_replica_changes_response::Event,
    project::{GetProject, ProjectStatusFilter},
};
use tokio::sync::watch;

use crate::{AppState, replication::ReplicationTiming};

async fn state() -> anyhow::Result<(tempfile::TempDir, AppState)> {
    let root = tempfile::tempdir()?;
    let database = root.path().join("pwf.sqlite3");
    pwf_migrator::run(&database).await?;
    let state = AppState::new(
        pwf_infra::database::build_pool(&database).await?,
        HomeDirectory::new(root.path().to_path_buf()),
        TomlSettingsStore::new(Some(root.path().join("config.toml"))),
    )
    .with_replication_timing(ReplicationTiming {
        heartbeat: Duration::from_hours(1),
        ..ReplicationTiming::default()
    });
    sqlx::query(
        "INSERT INTO projects (id, title, tasks_kind, tasks_path, last_task_number)
        VALUES ('FOO', 'foo', 'directory', ?, 1)",
    )
    .bind(root.path().join("tasks").to_string_lossy().as_ref())
    .execute(&state.pool)
    .await?;
    state.replica.record_local_changes().await?;
    Ok((root, state))
}

// Keep the runtime runnable while SQLite responds, so only explicit advances move paused time.
async fn complete<F: Future>(
    mut worker: Pin<&mut impl Future<Output = ()>>,
    operation: F,
) -> F::Output {
    tokio::pin!(operation);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let result = std::future::poll_fn(|context| {
            let _ = worker.as_mut().poll(context);
            Poll::Ready(operation.as_mut().poll(context))
        })
        .await;
        if let Poll::Ready(result) = result {
            return result;
        }
        assert!(
            Instant::now() < deadline,
            "operation did not complete without advancing time"
        );
        tokio::task::yield_now().await;
    }
}

#[tokio::test]
async fn failed_counter_reconciliation_retains_its_notice_until_retry_succeeds()
-> anyhow::Result<()> {
    let (_root, state) = state().await?;
    let mut notices = super::watch(&state.replica_hub)?;
    let heartbeat = tokio::time::timeout(Duration::from_secs(5), notices.recv())
        .await?
        .context("replica watch ended")??;
    assert!(matches!(heartbeat.event, Some(Event::Heartbeat(_))));
    let claims = tokio::time::timeout(Duration::from_secs(5), notices.recv())
        .await?
        .context("replica watch ended")??;
    assert!(matches!(claims.event, Some(Event::Claims(_))));
    tokio::time::pause();
    let (shutdown, receiver) = watch::channel(false);
    let worker = super::record_local_changes(&state, receiver);
    tokio::pin!(worker);
    let query = GetProject::new(
        ProjectId::try_new("FOO")?,
        ProjectStatusFilter::IncludingPaused,
    );

    complete(worker.as_mut(), state.projects.get_project(query.clone())).await?;
    complete(
        worker.as_mut(),
        sqlx::query(
            "CREATE TRIGGER reject_reconciliation BEFORE UPDATE ON replica_clock
        BEGIN SELECT RAISE(FAIL, 'temporary reconciliation outage'); END",
        )
        .execute(&state.pool),
    )
    .await?;
    complete(
        worker.as_mut(),
        state
            .projects
            .advance_task_sequence(&"FOO".parse()?, Some(&"FOO-0002".parse()?)),
    )
    .await?;

    complete(worker.as_mut(), state.projects.get_project(query.clone())).await?;
    complete(
        worker.as_mut(),
        sqlx::query("DROP TRIGGER reject_reconciliation").execute(&state.pool),
    )
    .await?;
    assert_eq!(*state.replica_hub.revision.borrow(), 0);
    tokio::time::advance(super::LOCAL_CHANGES_INTERVAL).await;
    let changed = complete(worker.as_mut(), notices.recv())
        .await
        .context("replica watch ended")??;
    let Some(Event::Changed(changed)) = changed.event else {
        anyhow::bail!("recovered counter reconciliation did not emit a change notice");
    };
    assert_eq!(
        complete(worker.as_mut(), state.replica.record_local_changes()).await?,
        0
    );
    let replica = complete(worker.as_mut(), state.replica.read_replica()).await?;
    assert_eq!(replica.task_sequences[&"FOO".parse()?], 2);

    tokio::time::advance(super::LOCAL_CHANGES_INTERVAL).await;
    complete(worker.as_mut(), state.projects.get_project(query)).await?;
    assert_eq!(*state.replica_hub.revision.borrow(), changed.revision);
    shutdown.send(true)?;
    worker.await;
    drop(notices);
    tokio::time::resume();
    state.pool.close().await;
    Ok(())
}
