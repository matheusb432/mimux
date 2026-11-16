#![cfg(test)]

//! Records read back the aggregates they version, referencing each other by shared identity.

use std::collections::HashSet;

use mimux_application::workspace::{
    list_workspace_records::{self, ListWorkspaceRecords},
    open_workspace_store::{self, OpenWorkspaceStore},
};
use mimux_models::workspace::{
    ProjectTabValue, TerminalActionReference, TerminalControlReference, WorkspaceRecord,
    WorkspaceRecordId, WorkspaceRecordKind, WorkspaceRecordValue, WorkspaceStoreIncarnation,
    WorkspaceSyncRevision,
};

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
    ] {
        sqlx::query(statement).execute(&pool).await.unwrap();
    }
    pool
}

#[tokio::test]
async fn every_live_aggregate_reads_as_a_record_whose_references_name_other_records() {
    let directory = tempfile::tempdir().unwrap();
    let pool = seeded_pool(directory.path()).await;
    let mut connection = pool.acquire().await.unwrap();
    let opened = open_workspace_store::execute(
        OpenWorkspaceStore {
            fresh_incarnation: WorkspaceStoreIncarnation::new(1),
        },
        &mut connection,
    )
    .await
    .unwrap();

    let mut records = Vec::new();
    let mut after = WorkspaceSyncRevision::default();
    loop {
        let page = list_workspace_records::execute(
            ListWorkspaceRecords {
                after,
                through: opened.identity.sync_rev,
            },
            &mut connection,
        )
        .await
        .unwrap();
        after = page.through();
        let done = page.records().is_empty();
        records.extend(page.into_records());
        if done || after == opened.identity.sync_rev {
            break;
        }
    }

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
            _ => {}
        }
    }
}
