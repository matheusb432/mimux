use pwf_infra::user_settings::TomlSettingsStore;
use pwf_models::{project::HomeDirectory, task::TaskId};

use super::*;

#[tokio::test]
async fn a_peers_claims_show_from_its_presence_list_until_its_stream_ends() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let database = root.path().join("mimux.db");
    crate::state::migrate_test_database(&database).await?;
    let state = AppState::with_test_catalogue(
        pwf_infra::database::build_pool(&database).await?,
        HomeDirectory::new(root.path().to_path_buf()),
        TomlSettingsStore::new(Some(root.path().join("config.toml"))),
        crate::state::standalone_fleet(),
    );
    let module = TasksModule::from_state(state.clone(), LegacyImport::Absent);
    let task = TaskId::try_new("FOO-0001")?;
    let claim = pb::TaskClaim {
        task_id: task.to_string(),
        agent: "claude".into(),
        box_name: Some("gus".into()),
        claimed_at: "2026-11-19T10:00:00-03:00".into(),
        ..pb::TaskClaim::default()
    }
    .encode_to_vec();

    module.receive_peer_claims("gus", &[claim.as_slice()])?;
    let shown = state
        .task_claims
        .get(&task)
        .map(|claim| claim.claimant.agent);
    assert_eq!(
        shown.map(|agent| agent.to_string()),
        Some("claude".to_owned())
    );
    assert_eq!(module.local_claims_presence(), Vec::<Vec<u8>>::new());
    assert!(
        module
            .receive_peer_claims("gus", &[b"not a claim".as_slice()])
            .is_err()
    );

    module.forget_peer_claims("gus");
    assert!(state.task_claims.get(&task).is_none());
    module.stop().await;
    Ok(())
}
