//! Tools' layout records: a peer's choice, its missing layout, and the layout's deletion.

use mimux_models::{terminal_activity::TerminalTool, workspace::TerminalToolLayoutValue};

use super::*;

fn tool_record(
    sync_rev: u64,
    tool: TerminalTool,
    version: ReplicaVersion,
    layout: Option<SharedId>,
) -> WorkspaceRecord {
    record(
        sync_rev,
        WorkspaceRecordId::TerminalToolLayout(tool),
        version,
        Some(WorkspaceRecordValue::TerminalToolLayout(
            TerminalToolLayoutValue {
                terminal_layout: layout,
            },
        )),
    )
}

async fn tool_layout(database: &Database, tool: TerminalTool) -> Option<String> {
    sqlx::query_scalar(
        "SELECT layout.shared_id FROM terminal_tool_layout AS tool \
         LEFT JOIN terminal_layout AS layout USING (terminal_layout_id) \
         WHERE tool.terminal_tool = ?1",
    )
    .bind(tool.as_str())
    .fetch_one(&database.pool)
    .await
    .unwrap()
}

/// A tool's layout waits for its layout, applies with it, and clears at the deletion's version
/// when the peer deletes that layout.
#[tokio::test]
async fn a_tools_layout_follows_the_peers_choice_and_its_layouts_deletion() {
    let database = database().await;
    let layout = SharedId::from_random_bytes([6; 16]);
    let waiting = apply(
        &database,
        vec![tool_record(
            1,
            TerminalTool::Pwf,
            version(1),
            Some(layout.clone()),
        )],
    )
    .await;
    assert!(
        matches!(
            waiting.parked.as_slice(),
            [(
                WorkspaceRecordId::TerminalToolLayout(TerminalTool::Pwf),
                ReplicaApplyRefusal::MissingReference(_)
            )]
        ),
        "{waiting:?}"
    );

    let layout_value = TerminalLayoutValue {
        title: "Tablet".to_owned(),
        icon_id: "tablet".to_owned(),
        color: "#336699".to_owned(),
        cmd_palette_menu: shared_id(
            &database,
            "SELECT shared_id FROM cmd_palette_menu WHERE shared_id IS NOT NULL LIMIT 1",
        )
        .await,
        keybar: shared_id(&database, "SELECT shared_id FROM terminal_keybar LIMIT 1").await,
        controls: shared_id(&database, "SELECT shared_id FROM terminal_controls LIMIT 1").await,
    };
    apply(
        &database,
        vec![record(
            2,
            WorkspaceRecordId::TerminalLayout(layout.clone()),
            version(2),
            Some(WorkspaceRecordValue::TerminalLayout(layout_value)),
        )],
    )
    .await;
    assert_eq!(
        tool_layout(&database, TerminalTool::Pwf).await.as_deref(),
        Some(layout.as_str())
    );

    let deleted_at = version(5);
    apply(
        &database,
        vec![record(
            3,
            WorkspaceRecordId::TerminalLayout(layout),
            deleted_at.clone(),
            None,
        )],
    )
    .await;
    assert_eq!(tool_layout(&database, TerminalTool::Pwf).await, None);
    let stamped: (i64, String) = sqlx::query_as(
        "SELECT version_hlc, version_machine FROM replica_record \
         WHERE kind = 'core.terminal_tool_layout' AND key = 'pwf'",
    )
    .fetch_one(&database.pool)
    .await
    .unwrap();
    assert_eq!(
        stamped,
        (deleted_at.hlc.get(), deleted_at.machine.to_string())
    );
}
