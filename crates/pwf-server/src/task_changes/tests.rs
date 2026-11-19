use std::time::Duration;

use pwf_application::ports::task_change_log::TaskChangeLog as _;
use pwf_infra::user_settings::TomlSettingsStore;
use pwf_models::{
    project::HomeDirectory,
    task::{TaskId, TaskStatus},
};
use pwf_wire::change::{NewTaskChange, TaskChangeEvent, TaskChangeKind, TaskChangeOrigin};

use crate::AppState;

const OBSERVATION_TIMEOUT: Duration = Duration::from_secs(5);

async fn state() -> anyhow::Result<(tempfile::TempDir, AppState)> {
    let root = tempfile::tempdir()?;
    let database_path = root.path().join("pwf.sqlite3");
    crate::state::migrate_test_database(&database_path).await?;
    let pool = pwf_infra::database::build_pool(&database_path).await?;
    let state = AppState::with_test_catalogue(
        pool,
        HomeDirectory::new(root.path().to_path_buf()),
        TomlSettingsStore::new(Some(root.path().join("config.toml"))),
        crate::state::standalone_fleet(),
    );
    Ok((root, state))
}

#[tokio::test]
async fn blocked_watchers_recover_lagged_changes_from_the_log_in_order() -> anyhow::Result<()> {
    const CHANGES: u64 = 600;
    let (_root, state) = state().await?;
    let mut receiver = super::watch(&state, None)
        .await
        .map_err(|status| anyhow::anyhow!("{status}"))?;
    for number in 1..=CHANGES {
        let change = state
            .task_changes
            .record(
                NewTaskChange {
                    task_id: TaskId::try_new(format!("FOO-{number:04}"))?,
                    kind: TaskChangeKind::Created,
                    status: Some(TaskStatus::Active),
                    revision: None,
                    origin: TaskChangeOrigin::File,
                },
                None,
            )
            .await?;
        state.task_change_hub.publish(change);
    }

    let mut delivered = Vec::new();
    while delivered.len() < usize::try_from(CHANGES)? {
        let item = tokio::time::timeout(OBSERVATION_TIMEOUT, receiver.recv())
            .await?
            .ok_or_else(|| anyhow::anyhow!("watch stream ended"))?
            .map_err(|status| anyhow::anyhow!("{status}"))?;
        if let TaskChangeEvent::Changes(changes) = TaskChangeEvent::try_from(item)? {
            delivered.extend(changes.into_iter().map(|change| change.seq.get()));
        }
    }
    assert_eq!(delivered, (1..=CHANGES).collect::<Vec<_>>());
    Ok(())
}
