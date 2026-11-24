//! Joining a workspace: gus becomes a copy of the tower but for its devices, refusals stop a
//! join before it changes either box, and alike actions collapse.

use std::path::Path;

use mimux_wire::pb;

use super::{
    DEVICES, FILE_ICON_THEME, Peer, Relay, SAVED_TABS, database_with, peer_with,
    set_file_icon_theme,
};

const WORK_PROJECTS: &str = "SELECT group_concat(project_id, ' ') FROM (SELECT project_id \
     FROM profile_project JOIN profile USING (profile_id) \
     WHERE profile.name = 'work' ORDER BY profile_project.position)";
const WORK_SHARED_ID: &str = "SELECT shared_id FROM profile WHERE name = 'work'";
const LAYOUT_SHARED_IDS: &str = "SELECT group_concat(shared_id, ' ') FROM (SELECT shared_id FROM terminal_layout ORDER BY title)";

/// Two boxes that have not joined, each with its own database: they share the project `ALP`,
/// each holds a project, a tab, and a device the other lacks, and their profile `work` lists its
/// projects differently.
async fn unjoined_peers(relay: &Relay) -> (Peer, Peer) {
    let tower_source = tempfile::tempdir().unwrap();
    let tower_database = database_with(
        tower_source.path(),
        &[
            "INSERT INTO profile (name, position, appearance_color) VALUES ('work', 0, '#f47700')",
            "INSERT INTO project (project_id, display_name, directory, mux_session_name) \
             VALUES ('ALP', 'Alpha', '/tmp', 'alpha'), ('BET', 'Beta', '/var', 'beta')",
            "INSERT INTO profile_project (profile_id, project_id, position) \
             SELECT profile_id, 'ALP', 0 FROM profile UNION ALL \
             SELECT profile_id, 'BET', 1 FROM profile",
            "INSERT INTO project_terminal_tab (project_id, host, session_name, position) \
             VALUES ('ALP', NULL, 'alpha', 0)",
            "INSERT INTO paired_device (device_id, credential_hash, label, origin, created_at) \
             VALUES ('aa' || lower(hex(randomblob(15))), randomblob(32), 'Phone', \
                     'https://tower.example', 1)",
        ],
    )
    .await;
    let gus_source = tempfile::tempdir().unwrap();
    let gus_database = database_with(
        gus_source.path(),
        &[
            "INSERT INTO profile (name, position, appearance_color) VALUES ('work', 0, '#f47700')",
            "INSERT INTO project (project_id, display_name, directory, mux_session_name) \
             VALUES ('ALP', 'Alpha', '/tmp', 'alpha'), ('GAM', 'Gamma', '/srv', 'gamma')",
            "INSERT INTO profile_project (profile_id, project_id, position) \
             SELECT profile_id, 'GAM', 0 FROM profile UNION ALL \
             SELECT profile_id, 'ALP', 1 FROM profile",
            "INSERT INTO project_terminal_tab (project_id, host, session_name, position) \
             VALUES ('ALP', NULL, 'alpha-1', 0)",
            "INSERT INTO paired_device (device_id, credential_hash, label, origin, created_at) \
             VALUES ('bb' || lower(hex(randomblob(15))), randomblob(32), 'Tablet', \
                     'https://gus.example', 1)",
            "UPDATE system_settings SET file_icon_theme = 'material'",
        ],
    )
    .await;
    let tower = peer_with("tower", "gus", relay, &tower_database, false).await;
    let gus = peer_with("gus", "tower", relay, &gus_database, false).await;
    assert_ne!(
        tower.scalar::<String>(LAYOUT_SHARED_IDS).await,
        gus.scalar::<String>(LAYOUT_SHARED_IDS).await,
        "each box minted its own shared IDs"
    );
    (tower, gus)
}

/// Each profile the server lists, by name with its shared ID.
async fn listed_profile_shared_ids(peer: &Peer) -> Vec<(String, Option<String>)> {
    pb::profile_service_client::ProfileServiceClient::new(peer.channel().await)
        .list_profiles(pb::ListProfilesRequest {})
        .await
        .unwrap()
        .into_inner()
        .profiles
        .into_iter()
        .map(|profile| (profile.name, profile.shared_id))
        .collect()
}

/// Waits until `peer` holds the tower's workspace with both boxes' devices, and replicates its
/// other box.
async fn assert_copied(peer: &Peer) {
    let copied = "ALP BET".to_owned();
    assert_eq!(peer.wait_for(WORK_PROJECTS, &copied).await, copied);
    let tabs = "tower:alpha".to_owned();
    assert_eq!(peer.wait_for(SAVED_TABS, &tabs).await, tabs);
    assert_eq!(peer.wait_for(DEVICES, &2_i64).await, 2);
    let latte = "catppuccin_latte".to_owned();
    assert_eq!(peer.wait_for(FILE_ICON_THEME, &latte).await, latte);
    assert_eq!(peer.scalar::<i64>(GAMMA).await, 0);
    assert_eq!(peer.scalar::<i64>(PROFILE_PEERS).await, 1);
}

const GAMMA: &str = "SELECT count(*) FROM project WHERE project_id = 'GAM'";
const WORK_ROW: &str = "SELECT profile_id FROM profile WHERE name = 'work'";

/// What the join does to gus, by kind and change, as the dry run reports it.
fn host_changes(response: &pb::JoinWorkspaceResponse) -> Vec<String> {
    response
        .host_changes
        .iter()
        .flat_map(|changes| {
            [
                ("deletes", &changes.deleted),
                ("replaces", &changes.replaced),
                ("keeps", &changes.kept),
            ]
            .into_iter()
            .flat_map(move |(verb, records)| {
                records.iter().map(move |record| format!("{verb} {record}"))
            })
        })
        .collect()
}

#[tokio::test]
async fn joining_makes_the_gus_a_copy_of_the_tower_but_for_its_devices_after_backing_up_both() {
    let relay = Relay::start().await;
    let (tower, gus) = unjoined_peers(&relay).await;
    let mut workspace =
        pb::workspace_service_client::WorkspaceServiceClient::new(tower.channel().await);
    let work_row: i64 = gus.scalar(WORK_ROW).await;

    let dry_run = join(&tower, true).await;
    assert!(!dry_run.joined);
    assert!(dry_run.local_backup.is_none());
    assert_eq!((dry_run.refused.len(), dry_run.peer_refused.len()), (0, 0));
    let changes = host_changes(&dry_run);
    for change in [
        "deletes project GAM (Gamma)",
        "replaces tabs of ALP, losing gus:alpha-1",
        "replaces projects of profile work, losing GAM",
        "replaces settings",
        "keeps device Tablet",
    ] {
        assert!(
            changes.iter().any(|reported| reported == change),
            "{change}: {changes:?}"
        );
    }
    assert_eq!(gus.scalar::<String>(WORK_PROJECTS).await, "GAM ALP");
    assert_eq!(tower.scalar::<i64>(DEVICES).await, 1);
    assert_eq!(tower.scalar::<i64>(PROFILE_PEERS).await, 0);

    let joined = join(&tower, false).await;
    assert!(joined.joined, "{joined:?}");
    for backup in [&joined.local_backup, &joined.peer_backup] {
        let backup = backup.as_ref().unwrap();
        assert!(Path::new(backup).exists(), "{backup}");
    }

    assert_copied(&tower).await;
    assert_copied(&gus).await;
    assert_eq!(
        gus.scalar::<i64>(WORK_ROW).await,
        work_row,
        "the profile both held keeps its row on gus"
    );
    assert_eq!(
        gus.scalar::<String>(WORK_SHARED_ID).await,
        tower.scalar::<String>(WORK_SHARED_ID).await
    );
    assert_eq!(
        gus.scalar::<String>(LAYOUT_SHARED_IDS).await,
        tower.scalar::<String>(LAYOUT_SHARED_IDS).await
    );
    assert_eq!(
        listed_profile_shared_ids(&tower).await,
        listed_profile_shared_ids(&gus).await,
        "a client keeps its profile across the boxes by the shared ID each lists"
    );

    tower.sync().await;
    gus.sync().await;
    set_file_icon_theme(&tower, pb::FileIconTheme::Material).await;
    assert_eq!(
        gus.wait_for(FILE_ICON_THEME, &"material".to_owned()).await,
        "material"
    );

    let left = workspace
        .leave_workspace(pb::LeaveWorkspaceRequest {
            host: "gus".to_owned(),
        })
        .await
        .unwrap()
        .into_inner();
    assert!(left.left);
    assert_eq!(
        tower
            .scalar::<i64>("SELECT count(*) FROM replica_peer")
            .await,
        0
    );
}

const PROFILE_PEERS: &str = "SELECT count(*) FROM replica_peer";

async fn join(peer: &Peer, dry_run: bool) -> pb::JoinWorkspaceResponse {
    pb::workspace_service_client::WorkspaceServiceClient::new(peer.channel().await)
        .join_workspace(pb::JoinWorkspaceRequest {
            host: "gus".to_owned(),
            dry_run,
        })
        .await
        .unwrap()
        .into_inner()
}

fn refused_keys(refused: &[pb::WorkspaceRefusedRecord]) -> Vec<(String, String)> {
    refused
        .iter()
        .map(|record| (record.kind.clone(), record.key.clone()))
        .collect()
}

#[tokio::test]
async fn a_join_stops_before_changing_either_box_when_the_gus_would_refuse_a_write() {
    let relay = Relay::start().await;
    let (tower, gus) = unjoined_peers(&relay).await;
    gus.execute_statement(
        "CREATE TRIGGER refuse_beta BEFORE INSERT ON project WHEN NEW.project_id = 'BET' \
         BEGIN SELECT RAISE(ABORT, 'refused for the test'); END",
    )
    .await;

    let dry_run = join(&tower, true).await;
    assert_eq!(dry_run.refused, Vec::new());
    assert!(
        dry_run.peer_refused.iter().any(|record| {
            (record.kind.as_str(), record.key.as_str()) == ("core.project", "BET")
                && record.reason.contains("refused for the test")
        }),
        "the dry run reports gus's refusal and why: {:?}",
        dry_run.peer_refused
    );

    let stopped = join(&tower, false).await;
    assert!(!stopped.joined);
    assert_eq!(
        refused_keys(&stopped.peer_refused),
        refused_keys(&dry_run.peer_refused)
    );
    assert_eq!(
        (stopped.local_backup, stopped.peer_backup),
        (None, None),
        "a stopped join backs up nothing"
    );
    assert_eq!(gus.scalar::<String>(WORK_PROJECTS).await, "GAM ALP");
    assert_eq!(tower.scalar::<i64>(DEVICES).await, 1);
    assert_eq!(tower.scalar::<i64>(PROFILE_PEERS).await, 0);
    assert_eq!(gus.scalar::<i64>(PROFILE_PEERS).await, 0);
}

const MAKE_ACTIONS: &str = "SELECT count(*) FROM terminal_action_text WHERE terminal_text = 'make'";
const MAKE_ACTION: &str = "BEGIN; \
     INSERT INTO terminal_action (terminal_action_kind) VALUES ('text'); \
     INSERT INTO terminal_action_text (terminal_action_id, terminal_text, submit) \
     VALUES (last_insert_rowid(), 'make', 1); \
     COMMIT;";

#[tokio::test]
async fn a_join_keeps_one_of_the_gus_s_actions_alike_for_the_tower_s_and_deletes_the_rest() {
    let relay = Relay::start().await;
    let tower_source = tempfile::tempdir().unwrap();
    let tower_database = database_with(tower_source.path(), &[MAKE_ACTION]).await;
    let gus_source = tempfile::tempdir().unwrap();
    let gus_database = database_with(gus_source.path(), &[MAKE_ACTION, MAKE_ACTION]).await;
    let tower = peer_with("tower", "gus", &relay, &tower_database, false).await;
    let gus = peer_with("gus", "tower", &relay, &gus_database, false).await;

    let joined = join(&tower, false).await;
    assert!(joined.joined, "{joined:?}");
    assert_eq!(joined.peer_refused, Vec::new());
    for peer in [&tower, &gus] {
        assert_eq!(peer.wait_for(MAKE_ACTIONS, &1_i64).await, 1);
    }
}
