//! Records that wait parked for what they reference or clash with, tombstones that lose to
//! references held here, and applied records reaching readers.

use super::*;

#[tokio::test]
async fn a_record_waits_parked_for_what_it_references_then_applies() {
    let database = database().await;
    let keybar = SharedId::from_random_bytes([7; 16]);
    let layout = SharedId::from_random_bytes([8; 16]);
    let layout_value = TerminalLayoutValue {
        title: "Tablet".to_owned(),
        icon_id: "tablet".to_owned(),
        color: "#336699".to_owned(),
        cmd_palette_menu: shared_id(
            &database,
            "SELECT shared_id FROM cmd_palette_menu WHERE shared_id IS NOT NULL LIMIT 1",
        )
        .await,
        keybar: keybar.clone(),
        controls: shared_id(&database, "SELECT shared_id FROM terminal_controls LIMIT 1").await,
    };
    let parked = apply(
        &database,
        vec![record(
            1,
            WorkspaceRecordId::TerminalLayout(layout.clone()),
            version(1),
            Some(WorkspaceRecordValue::TerminalLayout(layout_value)),
        )],
    )
    .await;
    assert!(matches!(
        parked.parked.as_slice(),
        [(
            WorkspaceRecordId::TerminalLayout(_),
            ReplicaApplyRefusal::MissingReference(_)
        )]
    ));

    let applied = apply(
        &database,
        vec![record(
            2,
            WorkspaceRecordId::TerminalKeybar(keybar),
            version(2),
            Some(WorkspaceRecordValue::TerminalKeybar(TerminalKeybarValue {
                title: "Tablet keys".to_owned(),
                actions: Vec::new(),
            })),
        )],
    )
    .await;
    assert_eq!(applied.applied.len(), 2, "{applied:?}");
    assert_eq!(applied.parked, Vec::new());
    let layouts: i64 =
        sqlx::query_scalar("SELECT count(*) FROM terminal_layout WHERE title = 'Tablet'")
            .fetch_one(&database.pool)
            .await
            .unwrap();
    assert_eq!(layouts, 1);
    let version: (i64, String) = sqlx::query_as(
        "SELECT version_hlc, version_machine FROM replica_record \
         WHERE kind = 'core.terminal_layout' AND key = ?1",
    )
    .bind(layout.as_str())
    .fetch_one(&database.pool)
    .await
    .unwrap();
    assert_eq!(
        version.1, "gus",
        "an applied record keeps its peer's version"
    );
}

#[tokio::test]
async fn a_tombstone_of_a_record_still_referenced_here_loses_and_the_record_is_stamped_again() {
    let database = database().await;
    let keybar = shared_id(
        &database,
        "SELECT keybar.shared_id FROM terminal_layout AS layout \
         JOIN terminal_keybar AS keybar ON keybar.terminal_keybar_id = layout.terminal_keybar_id \
         LIMIT 1",
    )
    .await;
    let applied = apply(
        &database,
        vec![record(
            1,
            WorkspaceRecordId::TerminalKeybar(keybar.clone()),
            version(1),
            None,
        )],
    )
    .await;
    assert_eq!(
        applied.kept,
        [WorkspaceRecordId::TerminalKeybar(keybar.clone())],
        "{applied:?}"
    );
    let (hlc, machine, deleted): (i64, String, bool) = sqlx::query_as(
        "SELECT version_hlc, version_machine, deleted FROM replica_record \
         WHERE kind = 'core.terminal_keybar' AND key = ?1",
    )
    .bind(keybar.as_str())
    .fetch_one(&database.pool)
    .await
    .unwrap();
    assert_eq!((machine.as_str(), deleted), ("tower", false));
    assert!(
        hlc > version(1).hlc.get(),
        "the kept record outranks the tombstone"
    );
}

#[tokio::test]
async fn a_record_that_clashes_with_another_waits_and_an_older_one_changes_nothing() {
    let database = database().await;
    let clashing = apply(
        &database,
        vec![record(
            1,
            WorkspaceRecordId::Profile(SharedId::from_random_bytes([3; 16])),
            version(1),
            Some(WorkspaceRecordValue::Profile(ProfileValue {
                name: "work".to_owned(),
                file_filter: "profile_projects".to_owned(),
                appearance_icon: "rocket".to_owned(),
                appearance_color: "#abcdef".to_owned(),
                terminal_layout: None,
            })),
        )],
    )
    .await;
    assert!(matches!(
        clashing.parked.as_slice(),
        [(WorkspaceRecordId::Profile(_), ReplicaApplyRefusal::Clash(_))]
    ));

    let work = shared_id(
        &database,
        "SELECT shared_id FROM profile WHERE name = 'work'",
    )
    .await;
    let stale = apply(
        &database,
        vec![record(
            2,
            WorkspaceRecordId::Profile(work),
            ReplicaVersion {
                hlc: ReplicaHlc::new(1),
                machine: MachineName::try_new("gus".to_owned()).unwrap(),
            },
            None,
        )],
    )
    .await;
    assert_eq!(stale.applied, Vec::new());
    let profiles: i64 = sqlx::query_scalar("SELECT count(*) FROM profile")
        .fetch_one(&database.pool)
        .await
        .unwrap();
    assert_eq!(profiles, 1);
}

#[tokio::test]
async fn an_applied_project_reaches_project_cache_readers() {
    let database = database().await;
    let projects = database.db.projects();
    assert!(projects.list(&database.db).await.unwrap().is_empty());
    let id = ProjectId::try_new("ALP".to_owned()).unwrap();
    apply(
        &database,
        vec![record(
            1,
            WorkspaceRecordId::Project(id.clone()),
            version(1),
            Some(WorkspaceRecordValue::Project(Box::new(ProjectValue {
                display_name: "Alpha".to_owned(),
                directory: "/projects/alpha".to_owned(),
                mux_session_name: "alpha".to_owned(),
                color: None,
                appearance_icon: "folder-git-2".to_owned(),
                appearance_color_override: None,
                created_at: "2026-11-13T00:00:00.000Z".to_owned(),
                paused_at: None,
                viewable_extensions: "[\"md\"]".to_owned(),
                file_ignore_mode: "gitignore".to_owned(),
                upload_directory_kind: "relative".to_owned(),
                upload_directory: ".mimux/uploaded".to_owned(),
                push_notifications_enabled: None,
                terminal_tab_title: "icon_session_name".to_owned(),
                quick_read_mode: "all".to_owned(),
                terminal_layout: None,
                git_remote: None,
                affiliation: "personal".to_owned(),
                groups: Vec::new(),
                include_in_full_export: true,
                build_delivery: "on".to_owned(),
                paused_by: None,
                unmanaged_at: None,
            }))),
        )],
    )
    .await;
    assert!(
        projects
            .list(&database.db)
            .await
            .unwrap()
            .iter()
            .any(|project| *project.id() == id)
    );
}

/// A tombstone that arrives in an earlier page than the records that drop references to it waits
/// for them, instead of bringing the record back on both boxes.
#[tokio::test]
async fn a_referenced_tombstone_waits_while_more_follow_and_applies_once_the_reference_goes() {
    let database = database().await;
    let keybar = SharedId::from_random_bytes([3; 16]);
    let layout = SharedId::from_random_bytes([4; 16]);
    let layout_value = |keybar: SharedId| async {
        TerminalLayoutValue {
            title: "Tablet".to_owned(),
            icon_id: "tablet".to_owned(),
            color: "#336699".to_owned(),
            cmd_palette_menu: shared_id(
                &database,
                "SELECT shared_id FROM cmd_palette_menu WHERE shared_id IS NOT NULL LIMIT 1",
            )
            .await,
            keybar,
            controls: shared_id(&database, "SELECT shared_id FROM terminal_controls LIMIT 1").await,
        }
    };
    let other_keybar = shared_id(&database, "SELECT shared_id FROM terminal_keybar LIMIT 1").await;
    apply(
        &database,
        vec![
            record(
                1,
                WorkspaceRecordId::TerminalKeybar(keybar.clone()),
                version(1),
                Some(WorkspaceRecordValue::TerminalKeybar(TerminalKeybarValue {
                    title: "Tablet keys".to_owned(),
                    actions: Vec::new(),
                })),
            ),
            record(
                2,
                WorkspaceRecordId::TerminalLayout(layout.clone()),
                version(2),
                Some(WorkspaceRecordValue::TerminalLayout(
                    layout_value(keybar.clone()).await,
                )),
            ),
        ],
    )
    .await;

    let waiting = apply_page(
        &database,
        vec![record(
            4,
            WorkspaceRecordId::TerminalKeybar(keybar.clone()),
            version(4),
            None,
        )],
        false,
    )
    .await;
    assert_eq!(waiting.kept, Vec::new());
    assert!(matches!(
        waiting.parked.as_slice(),
        [(
            WorkspaceRecordId::TerminalKeybar(_),
            ReplicaApplyRefusal::Referenced
        )]
    ));

    let applied = apply(
        &database,
        vec![record(
            5,
            WorkspaceRecordId::TerminalLayout(layout),
            version(5),
            Some(WorkspaceRecordValue::TerminalLayout(
                layout_value(other_keybar).await,
            )),
        )],
    )
    .await;
    assert_eq!((applied.kept, applied.parked), (Vec::new(), Vec::new()));
    let keybars: i64 =
        sqlx::query_scalar("SELECT count(*) FROM terminal_keybar WHERE shared_id = ?1")
            .bind(keybar.as_str())
            .fetch_one(&database.pool)
            .await
            .unwrap();
    assert_eq!(keybars, 0);
}
