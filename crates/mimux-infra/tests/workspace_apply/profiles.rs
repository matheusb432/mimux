//! Profile records: layout deletions, emptied tabs and memberships, and project positions.

use super::*;

/// A deletion that clears a layout from a profile here stamps the profile at the deletion's
/// version, so the peer's later rename of that profile, in a later page, still applies.
#[tokio::test]
async fn a_profile_a_layout_deletion_changed_still_takes_the_peers_later_edit() {
    let database = database().await;
    let layout = SharedId::from_random_bytes([5; 16]);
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
            1,
            WorkspaceRecordId::TerminalLayout(layout.clone()),
            version(1),
            Some(WorkspaceRecordValue::TerminalLayout(layout_value)),
        )],
    )
    .await;
    sqlx::query(
        "UPDATE profile SET terminal_layout_id = \
         (SELECT terminal_layout_id FROM terminal_layout WHERE shared_id = ?1)",
    )
    .bind(layout.as_str())
    .execute(&database.pool)
    .await
    .unwrap();
    let work = shared_id(
        &database,
        "SELECT shared_id FROM profile WHERE name = 'work'",
    )
    .await;
    let deleted_at = version(5);
    apply_page(
        &database,
        vec![record(
            2,
            WorkspaceRecordId::TerminalLayout(layout),
            deleted_at.clone(),
            None,
        )],
        false,
    )
    .await;

    let renamed_at = ReplicaVersion {
        hlc: ReplicaHlc::new(deleted_at.hlc.get() + 1),
        machine: deleted_at.machine,
    };
    apply(
        &database,
        vec![record(
            3,
            WorkspaceRecordId::Profile(work),
            renamed_at,
            Some(WorkspaceRecordValue::Profile(ProfileValue {
                name: "renamed".to_owned(),
                file_filter: "profile_projects".to_owned(),
                appearance_icon: "folder-git-2".to_owned(),
                appearance_color: "#102030".to_owned(),
                terminal_layout: None,
            })),
        )],
    )
    .await;
    let name: String = sqlx::query_scalar("SELECT name FROM profile")
        .fetch_one(&database.pool)
        .await
        .unwrap();
    assert_eq!(name, "renamed");
}

/// A tombstone of a project's tabs or a profile's projects whose owner a later edit kept empties
/// them here as on the peer.
#[tokio::test]
async fn a_tabs_or_membership_tombstone_empties_an_owner_that_lives_on() {
    let database = database().await;
    let work = shared_id(
        &database,
        "SELECT shared_id FROM profile WHERE name = 'work'",
    )
    .await;
    apply(
        &database,
        vec![
            project_record(1, "ALP", 1, false),
            record(
                2,
                WorkspaceRecordId::ProjectTabs(project_id("ALP")),
                version(2),
                Some(WorkspaceRecordValue::ProjectTabs(ProjectTabsValue {
                    tabs: vec![ProjectTabValue {
                        machine: MachineName::try_new("gus".to_owned()).unwrap(),
                        session: SessionName::try_new("alp".to_owned()).unwrap(),
                    }],
                })),
            ),
            record(
                3,
                WorkspaceRecordId::ProfileProjects(work.clone()),
                version(3),
                Some(WorkspaceRecordValue::ProfileProjects(
                    ProfileProjectsValue {
                        shown: vec![project_id("ALP")],
                        paused: Vec::new(),
                    },
                )),
            ),
        ],
    )
    .await;
    assert_eq!(memberships(&database).await.len(), 1);

    let applied = apply(
        &database,
        vec![
            record(
                4,
                WorkspaceRecordId::ProjectTabs(project_id("ALP")),
                version(4),
                None,
            ),
            record(
                5,
                WorkspaceRecordId::ProfileProjects(work),
                version(5),
                None,
            ),
        ],
    )
    .await;
    assert_eq!(applied.applied.len(), 2, "{applied:?}");
    let (projects, tabs): (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM project), (SELECT count(*) FROM project_terminal_tab)",
    )
    .fetch_one(&database.pool)
    .await
    .unwrap();
    assert_eq!((projects, tabs), (1, 0));
    assert_eq!(memberships(&database).await, Vec::new());
}

/// Each project takes its position in a profile from whether it is paused here, whatever the
/// peer held, and pausing or resuming one through a record moves it as pausing here would.
#[tokio::test]
async fn a_profiles_projects_take_positions_from_whether_each_is_paused_here() {
    let database = database().await;
    let work = shared_id(
        &database,
        "SELECT shared_id FROM profile WHERE name = 'work'",
    )
    .await;
    apply(
        &database,
        vec![
            project_record(1, "ALP", 1, false),
            project_record(2, "BET", 2, true),
            project_record(3, "GAM", 3, false),
            record(
                4,
                WorkspaceRecordId::ProfileProjects(work),
                version(4),
                Some(WorkspaceRecordValue::ProfileProjects(
                    ProfileProjectsValue {
                        shown: vec![project_id("BET"), project_id("ALP")],
                        paused: vec![project_id("GAM")],
                    },
                )),
            ),
        ],
    )
    .await;
    let positioned = |pairs: &[(&str, Option<i64>)]| {
        pairs
            .iter()
            .map(|(project, position)| ((*project).to_owned(), *position))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        memberships(&database).await,
        positioned(&[("ALP", Some(0)), ("GAM", Some(1)), ("BET", None)])
    );

    let applied = apply(
        &database,
        vec![
            project_record(5, "ALP", 5, true),
            project_record(6, "BET", 6, false),
        ],
    )
    .await;
    assert!(
        applied
            .applied
            .iter()
            .any(|(_, effects)| !effects.profiles.is_empty()),
        "{applied:?}"
    );
    assert_eq!(
        memberships(&database).await,
        positioned(&[("GAM", Some(0)), ("BET", Some(1)), ("ALP", None)])
    );
}

fn profile_record(
    sync_rev: u64,
    id: &SharedId,
    offset: i64,
    name: &str,
    color: &str,
) -> WorkspaceRecord {
    record(
        sync_rev,
        WorkspaceRecordId::Profile(id.clone()),
        version(offset),
        Some(WorkspaceRecordValue::Profile(ProfileValue {
            name: name.to_owned(),
            file_filter: "profile_projects".to_owned(),
            appearance_icon: "folder-git-2".to_owned(),
            appearance_color: color.to_owned(),
            terminal_layout: None,
        })),
    )
}

/// A profile that took another's former name waits only until that rename arrives.
#[tokio::test]
async fn a_profile_that_took_a_renamed_profiles_name_applies_in_either_order() {
    let database = database().await;
    let work = shared_id(
        &database,
        "SELECT shared_id FROM profile WHERE name = 'work'",
    )
    .await;
    let taker = SharedId::from_random_bytes([7; 16]);

    let early = apply(
        &database,
        vec![profile_record(1, &taker, 2, "work", "#405060")],
    )
    .await;
    assert!(
        matches!(
            early.parked.as_slice(),
            [(WorkspaceRecordId::Profile(id), ReplicaApplyRefusal::Clash(_))] if *id == taker
        ),
        "{early:?}"
    );

    let applied = apply(
        &database,
        vec![profile_record(2, &work, 1, "renamed", "#102030")],
    )
    .await;
    assert!(applied.parked.is_empty(), "{applied:?}");
    let names: Vec<(String, String)> =
        sqlx::query_as("SELECT name, shared_id FROM profile ORDER BY position")
            .fetch_all(&database.pool)
            .await
            .unwrap();
    assert_eq!(
        names,
        [
            ("renamed".to_owned(), work.as_str().to_owned()),
            ("work".to_owned(), taker.as_str().to_owned()),
        ]
    );
}
