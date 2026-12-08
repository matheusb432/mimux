#![cfg(test)]

//! Records read back the aggregates they version, referencing each other by shared identity.

use std::collections::HashSet;

use mimux_application::{
    ports::app_db::AppDb as _,
    workspace::kinds::{CoreRecordKinds, core_records},
};
use mimux_infra::{app_db::SqliteAppDb, workspace::store::SqliteWorkspaceStore};
use mimux_models::workspace::{
    ProjectTabValue, TerminalActionReference, TerminalControlReference, WorkspaceRecord,
    WorkspaceRecordId, WorkspaceRecordKind, WorkspaceRecordValue,
};
use mimux_replica_application::{
    list_replica_records::{self, ListReplicaRecords},
    open_replica_store::{self, OpenReplicaStore},
};
use mimux_replica_models::{RecordEnvelope, ReplicaStoreIncarnation, ReplicaSyncRevision};

async fn seeded_pool(root: &std::path::Path) -> sqlx::SqlitePool {
    let pool = mimux_infra::db::build_runtime_pool(&mimux_infra::db::database_path_in(root))
        .await
        .unwrap();
    for statement in [
        "INSERT INTO local_machine (local_machine_id, name) VALUES (1, 'tower')",
        "INSERT INTO project (project_id, display_name, directory, mux_session_name) \
         VALUES ('ALP', 'Alpha', '/projects/alpha', 'alpha')",
        "INSERT INTO project_terminal_tab (project_id, host, session_name, position) \
         VALUES ('ALP', 'tower', 'alpha', 0), ('ALP', 'gus', 'alpha-1', 1)",
        "INSERT INTO profile (name, position, appearance_color) VALUES ('work', 0, '#102030')",
        "INSERT INTO profile_project (profile_id, project_id, position) \
         SELECT profile_id, 'ALP', 0 FROM profile WHERE name = 'work'",
        "INSERT INTO paired_device (device_id, credential_hash, label, origin, created_at) \
         VALUES (lower(hex(randomblob(16))), randomblob(32), 'Phone', 'https://tower.example', 1)",
        "INSERT INTO paired_device_passcode \
             (device_id, passcode_salt, passcode_hash, unlock_key, changed_at) \
         SELECT device_id, randomblob(16), randomblob(32), randomblob(32), 1 FROM paired_device",
    ] {
        sqlx::query(statement).execute(&pool).await.unwrap();
    }
    pool
}

/// Every record the store lists through `through`, page by page.
async fn records_through(
    db: &SqliteAppDb,
    kinds: &CoreRecordKinds<SqliteWorkspaceStore>,
    through: ReplicaSyncRevision,
) -> Vec<RecordEnvelope> {
    let mut records = Vec::new();
    let mut after = ReplicaSyncRevision::default();
    loop {
        let page = list_replica_records::execute(ListReplicaRecords { after, through }, db, kinds)
            .await
            .unwrap();
        after = page.through();
        let done = page.records().is_empty();
        records.extend(page.into_records());
        if done || after == through {
            return records;
        }
    }
}

#[tokio::test]
async fn every_live_aggregate_reads_as_a_record_whose_references_name_other_records() {
    let directory = tempfile::tempdir().unwrap();
    let pool = seeded_pool(directory.path()).await;
    let db = SqliteAppDb::new(pool.clone());
    let kinds = CoreRecordKinds::new(db.workspace()).unwrap();
    let opened = open_replica_store::execute(
        OpenReplicaStore {
            fresh_incarnation: ReplicaStoreIncarnation::new(1),
        },
        &db,
        &kinds,
    )
    .await
    .unwrap();

    let records = records_through(&db, &kinds, opened.identity.sync_rev).await;
    let records = core_records(&records).unwrap();
    let kinds: HashSet<WorkspaceRecordKind> =
        records.iter().map(|record| record.id().kind()).collect();
    assert_eq!(
        kinds,
        WorkspaceRecordKind::ALL.into_iter().collect::<HashSet<_>>()
    );
    assert!(records.iter().all(|record| record.value().is_some()));
    let ids: HashSet<&WorkspaceRecordId> = records.iter().map(WorkspaceRecord::id).collect();
    let action_exists = |action: &TerminalActionReference| match action {
        TerminalActionReference::BuiltIn(action) => {
            ids.contains(&WorkspaceRecordId::TerminalBuiltInAction(*action))
        }
        TerminalActionReference::Custom(id) => {
            ids.contains(&WorkspaceRecordId::TerminalAction(id.clone()))
        }
    };
    let control_exists = |control: &TerminalControlReference| match control {
        TerminalControlReference::Widget(widget) => {
            ids.contains(&WorkspaceRecordId::TerminalWidgetControl(*widget))
        }
        TerminalControlReference::Action(action) => action_exists(action),
    };
    for record in &records {
        match record.value().unwrap() {
            WorkspaceRecordValue::ProjectTabs(tabs) => {
                let tabs: Vec<_> = tabs
                    .tabs
                    .iter()
                    .map(|ProjectTabValue { machine, session }| format!("{machine}:{session}"))
                    .collect();
                assert_eq!(tabs, ["tower:alpha", "gus:alpha-1"]);
            }
            WorkspaceRecordValue::ProfileProjects(projects) => {
                assert_eq!(projects.shown.len(), 1);
            }
            WorkspaceRecordValue::TerminalKeybar(keybar) => {
                assert!(keybar.actions.iter().all(action_exists), "{keybar:?}");
            }
            WorkspaceRecordValue::TerminalControls(controls) => {
                assert!(
                    controls
                        .variants
                        .iter()
                        .flat_map(|variant| &variant.placements)
                        .all(|placement| control_exists(&placement.control))
                );
            }
            WorkspaceRecordValue::TerminalLayout(layout) => {
                assert!(ids.contains(&WorkspaceRecordId::CmdPaletteMenu(
                    layout.cmd_palette_menu.clone()
                )));
                assert!(ids.contains(&WorkspaceRecordId::TerminalKeybar(layout.keybar.clone())));
                assert!(ids.contains(&WorkspaceRecordId::TerminalControls(
                    layout.controls.clone()
                )));
            }
            WorkspaceRecordValue::SystemSettings(settings) => {
                assert!(ids.contains(&WorkspaceRecordId::TerminalLayout(
                    settings.default_terminal_layout.clone()
                )));
            }
            WorkspaceRecordValue::TerminalToolLayout(tool) => {
                let layout = tool.terminal_layout.clone().unwrap();
                assert!(ids.contains(&WorkspaceRecordId::TerminalLayout(layout)));
            }
            _ => {}
        }
    }
}
