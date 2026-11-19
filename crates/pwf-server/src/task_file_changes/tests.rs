use std::{
    collections::BTreeMap,
    fs,
    num::NonZeroUsize,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::Context as _;
use pwf_application::{
    ports::task_change_log::TaskChangeLog as _,
    task::{
        claim_task,
        task_claims::{ClaimGrant, ClaimOutcome},
    },
};
use pwf_infra::{obsidian::TaskDirectoryWatcher, user_settings::TomlSettingsStore};
use pwf_models::{
    project::{HomeDirectory, ProjectId},
    task::TaskStatus,
};
use pwf_wire::{
    change::{ChangeSeq, TaskChangeEvent, TaskChangeKind, TaskChangeOrigin},
    task::claim::{ClaimTask, Claimant, TaskClaimRelease},
};

use super::WatchedProject;
use crate::AppState;

struct Fixture {
    root: tempfile::TempDir,
    state: AppState,
    directory: PathBuf,
    watcher: TaskDirectoryWatcher,
    projects: BTreeMap<ProjectId, WatchedProject>,
}

async fn fixture() -> anyhow::Result<Fixture> {
    let root = tempfile::tempdir()?;
    let database = root.path().join("pwf.sqlite3");
    crate::state::migrate_test_database(&database).await?;
    let state = AppState::new(
        pwf_infra::database::build_pool(&database).await?,
        HomeDirectory::new(root.path().to_path_buf()),
        TomlSettingsStore::new(Some(root.path().join("config.toml"))),
        crate::state::standalone_fleet(),
    );
    let directory = root.path().join("tasks");
    fs::create_dir(&directory)?;
    sqlx::query(
        "INSERT INTO tasks_projects (id, title, tasks_kind, tasks_path) VALUES ('FOO', 'foo', 'directory', ?)",
    )
    .bind(directory.to_str().context("task directory is not Unicode")?)
    .execute(&state.pool)
    .await?;
    write_task(&directory, "FOO-0001", "active")?;
    write_task(&directory, "FOO-0002", "active")?;
    let mut watcher = TaskDirectoryWatcher::new()?;
    let mut projects = BTreeMap::new();
    super::resync_projects(&state, &mut watcher, &mut projects).await;
    assert!(projects[&"FOO".parse()?].observed.is_some());
    Ok(Fixture {
        root,
        state,
        directory,
        watcher,
        projects,
    })
}

fn write_task(directory: &Path, id: &str, status: &str) -> anyhow::Result<()> {
    fs::write(
        directory.join(format!("{id}.md")),
        format!("---\nid: {id}\ntitle: Recovery task\nstatus: {status}\n---\n\nTask body.\n"),
    )?;
    Ok(())
}

async fn changes(
    state: &AppState,
) -> anyhow::Result<Vec<(String, TaskChangeKind, Option<TaskStatus>)>> {
    let snapshot = state
        .task_changes
        .read_page(
            Some(ChangeSeq::BEFORE_FIRST),
            NonZeroUsize::new(16).unwrap(),
        )
        .await?;
    Ok(snapshot
        .changes
        .into_iter()
        .map(|change| {
            assert_eq!(change.origin, TaskChangeOrigin::File);
            (change.task_id.to_string(), change.kind, change.status)
        })
        .collect())
}

async fn claim(state: &AppState, id: &str) -> anyhow::Result<ClaimGrant> {
    match claim_task::execute(
        ClaimTask {
            task_id: id.parse()?,
            claimant: Claimant {
                agent: pwf_models::claim::ClaimAgent::try_new("codex")?,
                box_name: None,
                session_id: None,
                conversation_id: None,
            },
            takeover: false,
        },
        &state.store,
        &state.projects,
        &state.clock,
        &state.task_claims,
    )
    .await?
    {
        ClaimOutcome::Granted(grant) => Ok(grant),
        ClaimOutcome::Held(_) => anyhow::bail!("task already has a claim"),
    }
}

#[tokio::test]
async fn failed_imports_publish_committed_changes_and_release_their_claims() -> anyhow::Result<()> {
    let mut fixture = fixture().await?;
    let mut first = claim(&fixture.state, "FOO-0001").await?;
    let mut second = claim(&fixture.state, "FOO-0002").await?;
    let mut events = crate::task_changes::watch(&fixture.state, None).await?;
    let first_event = tokio::time::timeout(Duration::from_secs(5), events.recv())
        .await?
        .context("watch stream ended")??;
    assert!(matches!(
        TaskChangeEvent::try_from(first_event)?,
        TaskChangeEvent::Heartbeat { .. }
    ));
    sqlx::query(
        "CREATE TRIGGER reject_second_change BEFORE INSERT ON tasks_task_changes
        WHEN NEW.task_id = 'FOO-0002' BEGIN SELECT RAISE(FAIL, 'temporary log outage'); END",
    )
    .execute(&fixture.state.pool)
    .await?;
    write_task(&fixture.directory, "FOO-0001", "done")?;
    write_task(&fixture.directory, "FOO-0002", "done")?;
    super::import(
        &fixture.state,
        &mut fixture.watcher,
        fixture.projects.get_mut(&"FOO".parse()?).unwrap(),
    )
    .await;
    sqlx::query("DROP TRIGGER reject_second_change")
        .execute(&fixture.state.pool)
        .await?;
    write_task(&fixture.directory, "FOO-0002", "active")?;
    super::import(
        &fixture.state,
        &mut fixture.watcher,
        fixture.projects.get_mut(&"FOO".parse()?).unwrap(),
    )
    .await;

    assert_eq!(
        changes(&fixture.state).await?,
        [(
            "FOO-0001".into(),
            TaskChangeKind::Updated,
            Some(TaskStatus::Done)
        )]
    );
    assert_eq!(
        first.released.try_recv()?,
        Some(TaskClaimRelease::TaskClosed)
    );
    assert_eq!(second.released.try_recv()?, None);
    assert_eq!(
        fixture.state.task_claims.get(&second.claim.task_id),
        Some(second.claim.clone())
    );
    let delivered = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let event = events.recv().await.context("watch stream ended")??;
            match TaskChangeEvent::try_from(event)? {
                TaskChangeEvent::Changes(changes) => break anyhow::Ok(changes),
                TaskChangeEvent::Heartbeat { .. } => (),
            }
        }
    })
    .await??;
    assert_eq!(delivered.len(), 1);
    assert_eq!(delivered[0].task_id.as_ref(), "FOO-0001");
    drop(events);
    fixture
        .state
        .task_claims
        .release(&second.claim.task_id, second.token);
    fixture.state.pool.close().await;
    Ok(())
}

#[tokio::test]
async fn resync_retries_failed_imports_after_directory_recreation() -> anyhow::Result<()> {
    let mut fixture = fixture().await?;
    fs::rename(&fixture.directory, fixture.root.path().join("previous"))?;
    super::import(
        &fixture.state,
        &mut fixture.watcher,
        fixture.projects.get_mut(&"FOO".parse()?).unwrap(),
    )
    .await;
    fs::create_dir(&fixture.directory)?;
    write_task(&fixture.directory, "FOO-0002", "done")?;

    super::resync_projects(&fixture.state, &mut fixture.watcher, &mut fixture.projects).await;
    assert_eq!(
        changes(&fixture.state).await?,
        [
            (
                "FOO-0002".into(),
                TaskChangeKind::Updated,
                Some(TaskStatus::Done)
            ),
            (
                "FOO-0001".into(),
                TaskChangeKind::Deleted,
                Some(TaskStatus::Active)
            ),
        ]
    );
    fixture.state.pool.close().await;
    Ok(())
}

#[tokio::test]
async fn resync_retries_a_failed_import_with_the_same_directory_identity() -> anyhow::Result<()> {
    let mut fixture = fixture().await?;
    write_task(&fixture.directory, "FOO-0002", "done")?;
    sqlx::query("ALTER TABLE tasks_task_changes RENAME TO task_changes_unavailable")
        .execute(&fixture.state.pool)
        .await?;
    super::import(
        &fixture.state,
        &mut fixture.watcher,
        fixture.projects.get_mut(&"FOO".parse()?).unwrap(),
    )
    .await;
    sqlx::query("ALTER TABLE task_changes_unavailable RENAME TO tasks_task_changes")
        .execute(&fixture.state.pool)
        .await?;

    super::resync_projects(&fixture.state, &mut fixture.watcher, &mut fixture.projects).await;
    assert_eq!(
        changes(&fixture.state).await?,
        [(
            "FOO-0002".into(),
            TaskChangeKind::Updated,
            Some(TaskStatus::Done)
        )]
    );
    fixture.state.pool.close().await;
    Ok(())
}

#[tokio::test]
async fn resync_imports_a_replaced_directory_without_a_failed_import() -> anyhow::Result<()> {
    let mut fixture = fixture().await?;
    fs::rename(&fixture.directory, fixture.root.path().join("previous"))?;
    fs::create_dir(&fixture.directory)?;
    write_task(&fixture.directory, "FOO-0002", "done")?;

    super::resync_projects(&fixture.state, &mut fixture.watcher, &mut fixture.projects).await;
    assert_eq!(
        changes(&fixture.state).await?,
        [
            (
                "FOO-0002".into(),
                TaskChangeKind::Updated,
                Some(TaskStatus::Done)
            ),
            (
                "FOO-0001".into(),
                TaskChangeKind::Deleted,
                Some(TaskStatus::Active)
            ),
        ]
    );
    fixture.state.pool.close().await;
    Ok(())
}

#[tokio::test]
async fn resync_keeps_healthy_directory_bodies_unread() -> anyhow::Result<()> {
    let mut fixture = fixture().await?;
    write_task(&fixture.directory, "FOO-0002", "done")?;

    super::resync_projects(&fixture.state, &mut fixture.watcher, &mut fixture.projects).await;
    assert_eq!(changes(&fixture.state).await?, []);

    super::import(
        &fixture.state,
        &mut fixture.watcher,
        fixture.projects.get_mut(&"FOO".parse()?).unwrap(),
    )
    .await;
    assert_eq!(
        changes(&fixture.state).await?,
        [(
            "FOO-0002".into(),
            TaskChangeKind::Updated,
            Some(TaskStatus::Done)
        )]
    );
    fixture.state.pool.close().await;
    Ok(())
}

#[tokio::test]
async fn imports_file_finished_tasks_into_done_including_paused_projects() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let database = root.path().join("pwf.sqlite3");
    crate::state::migrate_test_database(&database).await?;
    let state = AppState::new(
        pwf_infra::database::build_pool(&database).await?,
        HomeDirectory::new(root.path().to_path_buf()),
        TomlSettingsStore::new(Some(root.path().join("config.toml"))),
        crate::state::standalone_fleet(),
    );
    let active = root.path().join("active");
    let paused = root.path().join("paused");
    for (id, directory, paused_at) in [
        ("FOO", &active, None),
        ("BAR", &paused, Some("2026-01-01T00:00:00Z")),
    ] {
        fs::create_dir(directory)?;
        sqlx::query(
            "INSERT INTO tasks_projects (id, title, tasks_kind, tasks_path, paused_at)
            VALUES (?, ?, 'directory', ?, ?)",
        )
        .bind(id)
        .bind(id.to_lowercase())
        .bind(
            directory
                .to_str()
                .context("task directory is not Unicode")?,
        )
        .bind(paused_at)
        .execute(&state.pool)
        .await?;
    }
    write_task(&active, "FOO-0001", "active")?;
    write_task(&active, "FOO-0002", "done")?;
    write_task(&paused, "BAR-0001", "cancelled")?;
    write_task(&paused, "BAR-0002", "active")?;
    fs::write(paused.join("BAR-0001.plan.md"), "# Plan\n")?;
    let mut watcher = TaskDirectoryWatcher::new()?;
    let mut projects = BTreeMap::new();

    super::resync_projects(&state, &mut watcher, &mut projects).await;

    assert!(active.join("FOO-0001.md").is_file());
    assert!(active.join("done/FOO-0002.md").is_file());
    assert!(!active.join("FOO-0002.md").exists());
    assert!(paused.join("done/BAR-0001.md").is_file());
    assert!(paused.join("done/BAR-0001.plan.md").is_file());
    assert!(paused.join("BAR-0002.md").is_file());

    write_task(&active.join("done"), "FOO-0002", "active")?;
    super::import(
        &state,
        &mut watcher,
        projects.get_mut(&"FOO".parse()?).unwrap(),
    )
    .await;
    assert!(active.join("FOO-0002.md").is_file());
    assert!(!active.join("done/FOO-0002.md").exists());
    assert_eq!(
        changes(&state).await?,
        [(
            "FOO-0002".into(),
            TaskChangeKind::Updated,
            Some(TaskStatus::Active)
        )]
    );
    state.pool.close().await;
    Ok(())
}
