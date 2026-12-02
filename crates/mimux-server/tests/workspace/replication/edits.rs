//! How edits replicate: edits, deletes, and reorders reach the other box, a deleted project's
//! module rows with it, concurrent edits converge, cursors resume, catalogs move for open clients,
//! and unsupported or refused peers show their state.

use std::time::{Duration, Instant};

use mimux_models::{
    ProfileId, ProfileName,
    profiles::update::{ObservedChange, ProfileUpdate},
};
use mimux_wire::pb;

use super::{
    FILE_ICON_THEME, Peer, Relay, SAVED_TABS, STREAM_WAIT_MAX, database_with, peer, peers,
    profile_id, set_file_icon_theme, support,
};

async fn open_tab(peer: &Peer, session: &str) {
    let profile = profile_id(peer, "work").await;
    pb::profile_terminal_tab_service_client::ProfileTerminalTabServiceClient::new(
        peer.channel().await,
    )
    .open_profile_terminal_tab(pb::OpenProfileTerminalTabRequest {
        profile_id: profile,
        session_name: session.to_owned(),
        ..Default::default()
    })
    .await
    .unwrap();
}

const BETA: &str = "SELECT count(*) FROM project WHERE project_id = 'BET'";
const BETA_MODULE_ROWS: &str = "SELECT \
    (SELECT count(*) FROM tasks_project_settings WHERE project_id = 'BET') \
    + (SELECT count(*) FROM git_project_settings WHERE project_id = 'BET')";
const PROFILE_ORDER: &str =
    "SELECT group_concat(name, ' ') FROM (SELECT name FROM profile ORDER BY position)";
#[tokio::test]
async fn edits_and_deletes_on_either_box_reach_the_other() {
    let relay = Relay::start().await;
    let (tower, gus) = peers(&relay).await;

    set_file_icon_theme(&tower, pb::FileIconTheme::Material).await;
    assert_eq!(
        gus.wait_for(FILE_ICON_THEME, &"material".to_owned()).await,
        "material"
    );

    open_tab(&gus, "alpha").await;
    let opened = "gus:alpha".to_owned();
    assert_eq!(tower.wait_for(SAVED_TABS, &opened).await, opened);
    open_tab(&tower, "alpha-1").await;
    let both = "gus:alpha tower:alpha-1".to_owned();
    assert_eq!(tower.wait_for(SAVED_TABS, &both).await, both);
    assert_eq!(gus.wait_for(SAVED_TABS, &both).await, both);

    let projects = pb::project_service_client::ProjectServiceClient::new(gus.channel().await);
    let directory = tempfile::tempdir().unwrap();
    let mut projects = projects;
    projects
        .create_project(support::create_project_request(&support::new_project(
            "BET",
            "Beta",
            directory.path(),
            "beta",
        )))
        .await
        .unwrap();
    assert_eq!(tower.wait_for(BETA, &1_i64).await, 1);
    gus.execute_statement(
        "INSERT INTO tasks_project_settings (project_id, tasks_kind, tasks_path) \
         VALUES ('BET', 'directory', '/tasks/beta'); \
         INSERT INTO git_project_settings (project_id) VALUES ('BET');",
    )
    .await;
    tower.sync().await;
    assert_eq!(tower.wait_for(BETA_MODULE_ROWS, &2_i64).await, 2);
    let mut projects = pb::project_service_client::ProjectServiceClient::new(tower.channel().await);
    projects
        .delete_project(pb::DeleteProjectRequest {
            project_id: "BET".to_owned(),
        })
        .await
        .unwrap();
    assert_eq!(gus.wait_for(BETA, &0_i64).await, 0);
    assert_eq!(gus.wait_for(BETA_MODULE_ROWS, &0_i64).await, 0);
    assert_eq!(
        gus.scalar::<i64>(
            "SELECT count(*) FROM replica_record WHERE kind = 'core.project' AND key = 'BET' \
             AND deleted = 1"
        )
        .await,
        1
    );
}

#[tokio::test]
async fn reordered_tabs_and_profiles_reach_the_other_box() {
    let relay = Relay::start().await;
    let (tower, gus) = peers(&relay).await;
    open_tab(&tower, "alpha").await;
    open_tab(&tower, "alpha-1").await;
    let opened = "tower:alpha tower:alpha-1".to_owned();
    assert_eq!(gus.wait_for(SAVED_TABS, &opened).await, opened);

    let session = |name: &str| pb::HostSessionName {
        host: None,
        session_name: name.to_owned(),
    };
    pb::profile_terminal_tab_service_client::ProfileTerminalTabServiceClient::new(
        tower.channel().await,
    )
    .reorder_project_terminal_tabs(pb::ReorderProjectTerminalTabsRequest {
        project_id: "ALP".to_owned(),
        sessions: vec![session("alpha-1"), session("alpha")],
        sessions_observed: vec![session("alpha"), session("alpha-1")],
    })
    .await
    .unwrap();
    let reordered = "tower:alpha-1 tower:alpha".to_owned();
    assert_eq!(gus.wait_for(SAVED_TABS, &reordered).await, reordered);

    let play = profile_id(&gus, "play").await;
    pb::profile_service_client::ProfileServiceClient::new(gus.channel().await)
        .delete_profile(pb::DeleteProfileRequest { profile_id: play })
        .await
        .unwrap();
    assert_eq!(
        tower.wait_for(PROFILE_ORDER, &"work".to_owned()).await,
        "work"
    );
}

#[tokio::test]
async fn a_renamed_profile_keeps_its_identity_on_the_other_box() {
    let relay = Relay::start().await;
    let (tower, gus) = peers(&relay).await;
    let gus_work = profile_id(&gus, "work").await;
    let mut changes = support::open_stream(
        gus.server.port(),
        pb::stream_open::Request::CatalogChanges(pb::WatchCatalogChangesRequest::default()),
    )
    .await;
    changes
        .message::<pb::WatchCatalogChangesResponse>()
        .await
        .unwrap()
        .unwrap();

    let mut profiles = pb::profile_service_client::ProfileServiceClient::new(tower.channel().await);
    profiles
        .update_profile(pb::UpdateProfileRequest::from(&ProfileUpdate::rename(
            ProfileId::try_new(profile_id(&tower, "work").await).unwrap(),
            ObservedChange {
                observed: ProfileName::try_new("work".to_owned()).unwrap(),
                replacement: ProfileName::try_new("renamed".to_owned()).unwrap(),
            },
        )))
        .await
        .unwrap();

    let renamed = "renamed play".to_owned();
    assert_eq!(gus.wait_for(PROFILE_ORDER, &renamed).await, renamed);
    let renamed_id: i64 = gus
        .scalar("SELECT profile_id FROM profile WHERE name = 'renamed'")
        .await;
    assert_eq!(renamed_id, gus_work);
    let moved = tokio::time::timeout(STREAM_WAIT_MAX, async {
        while let Ok(Some(response)) = changes.message::<pb::WatchCatalogChangesResponse>().await
            && !response.profiles
        {}
    })
    .await;
    assert!(moved.is_ok(), "gus announces the profile tower renamed");
}

#[tokio::test]
async fn concurrent_edits_converge_once_the_boxes_reconnect() {
    let relay = Relay::start().await;
    let (tower, gus) = peers(&relay).await;
    set_file_icon_theme(&tower, pb::FileIconTheme::CatppuccinMacchiato).await;
    let macchiato = "catppuccin_macchiato".to_owned();
    assert_eq!(gus.wait_for(FILE_ICON_THEME, &macchiato).await, macchiato);

    relay.cut("tower");
    relay.cut("gus");
    set_file_icon_theme(&tower, pb::FileIconTheme::Material).await;
    // The later edit wins; a few milliseconds keep both clocks from reading the same instant.
    tokio::time::sleep(Duration::from_millis(20)).await;
    set_file_icon_theme(&gus, pb::FileIconTheme::CatppuccinLatte).await;
    open_tab(&tower, "alpha").await;
    relay.route("tower", tower.server.port());
    relay.route("gus", gus.server.port());
    tower.sync().await;
    gus.sync().await;

    let latte = "catppuccin_latte".to_owned();
    assert_eq!(tower.wait_for(FILE_ICON_THEME, &latte).await, latte);
    assert_eq!(gus.wait_for(FILE_ICON_THEME, &latte).await, latte);
    let tab = "tower:alpha".to_owned();
    assert_eq!(gus.wait_for(SAVED_TABS, &tab).await, tab);
}

#[tokio::test]
async fn a_restarted_box_resumes_from_its_cursor() {
    let relay = Relay::start().await;
    let (tower, gus) = peers(&relay).await;
    set_file_icon_theme(&tower, pb::FileIconTheme::Material).await;
    assert_eq!(
        gus.wait_for(FILE_ICON_THEME, &"material".to_owned()).await,
        "material"
    );
    let cursor: i64 = gus
        .scalar("SELECT sync_rev FROM replica_peer WHERE peer_machine = 'tower'")
        .await;
    assert!(cursor > 0);

    let mut gus = gus;
    gus.server.stop();
    set_file_icon_theme(&tower, pb::FileIconTheme::CatppuccinLatte).await;
    open_tab(&tower, "alpha").await;
    let gus = gus.restart();
    relay.route("gus", gus.server.port());
    let latte = "catppuccin_latte".to_owned();
    assert_eq!(gus.wait_for(FILE_ICON_THEME, &latte).await, latte);
    let tab = "tower:alpha".to_owned();
    assert_eq!(gus.wait_for(SAVED_TABS, &tab).await, tab);
}

#[tokio::test]
async fn a_peer_whose_mimux_predates_replication_shows_as_unsupported() {
    let relay = Relay::start().await;
    let (tower, _gus) = peers(&relay).await;
    std::fs::write(tower.bin().join("workspace-predates"), "").unwrap();
    tower.sync().await;
    let deadline = Instant::now() + STREAM_WAIT_MAX;
    let state = loop {
        let replication = tower.replication().await;
        let state = replication
            .peers
            .into_iter()
            .find(|peer| peer.machine == "gus")
            .and_then(|peer| peer.state);
        if matches!(
            state,
            Some(pb::workspace_peer_replication::State::Unsupported(_))
        ) || Instant::now() > deadline
        {
            break state;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    assert!(
        matches!(
            &state,
            Some(pb::workspace_peer_replication::State::Unsupported(reason))
                if reason.contains("predates workspace replication")
        ),
        "{state:?}"
    );
}

#[tokio::test]
async fn a_change_from_the_other_box_moves_this_boxs_catalogs_for_open_clients() {
    let relay = Relay::start().await;
    let (tower, gus) = peers(&relay).await;
    let mut changes = support::open_stream(
        gus.server.port(),
        pb::stream_open::Request::CatalogChanges(pb::WatchCatalogChangesRequest {
            known: None,
            held_for_ms: Some(0),
        }),
    )
    .await;
    let first = changes
        .message::<pb::WatchCatalogChangesResponse>()
        .await
        .unwrap()
        .unwrap();
    let projects_before = first.revisions.unwrap().projects;

    let directory = tempfile::tempdir().unwrap();
    pb::project_service_client::ProjectServiceClient::new(tower.channel().await)
        .create_project(support::create_project_request(&support::new_project(
            "GAM",
            "Gamma",
            directory.path(),
            "gamma",
        )))
        .await
        .unwrap();
    let moved_past = |response: &pb::WatchCatalogChangesResponse| {
        response.projects
            && response
                .revisions
                .is_some_and(|revisions| revisions.projects > projects_before)
    };
    let moved = tokio::time::timeout(STREAM_WAIT_MAX, async {
        while let Ok(Some(response)) = changes.message::<pb::WatchCatalogChangesResponse>().await
            && !moved_past(&response)
        {}
    })
    .await;
    assert!(moved.is_ok(), "gus announces the project tower created");
}

const TABLET_LAYOUTS: &str = "SELECT count(*) FROM terminal_layout WHERE title = 'Tablet'";
const WORK_PROFILES: &str = "SELECT count(*) FROM profile WHERE name = 'work'";
const RENAMED_PROFILES: &str = "SELECT count(*) FROM profile WHERE name = 'renamed'";

/// gus deletes a layout its profile uses, changes more records than one page holds, then
/// renames the profile, while the tower cannot reach it. The tower then reads the deletion a page
/// before the rename, and the rename still stands on both boxes.
#[tokio::test]
async fn a_peers_later_edit_survives_a_deletion_read_a_page_before_it() {
    let relay = Relay::start().await;
    let shared = tempfile::tempdir().unwrap();
    let database = database_with(
        shared.path(),
        &[
            "INSERT INTO profile (name, position, appearance_color) VALUES ('work', 0, '#f47700')",
            "INSERT INTO terminal_layout \
             (title, icon_id, color, cmd_palette_menu_id, terminal_keybar_id) \
             SELECT 'Tablet', icon_id, color, cmd_palette_menu_id, terminal_keybar_id \
             FROM terminal_layout ORDER BY terminal_layout_id LIMIT 1",
            "INSERT INTO terminal_layout_controls (terminal_layout_id, terminal_controls_id) \
             SELECT (SELECT terminal_layout_id FROM terminal_layout WHERE title = 'Tablet'), \
                 terminal_controls_id \
             FROM terminal_layout_controls ORDER BY terminal_layout_id LIMIT 1",
            "UPDATE profile SET terminal_layout_id = \
             (SELECT terminal_layout_id FROM terminal_layout WHERE title = 'Tablet')",
        ],
    )
    .await;
    let tower = peer("tower", "gus", &relay, &database).await;
    let gus = peer("gus", "tower", &relay, &database).await;
    tower.sync().await;
    gus.sync().await;
    assert_eq!(tower.scalar::<i64>(TABLET_LAYOUTS).await, 1);

    relay.cut("gus");
    gus.execute_statement("DELETE FROM terminal_layout WHERE title = 'Tablet'")
        .await;
    gus.execute_statement(
        "WITH RECURSIVE counter (value) AS ( \
             SELECT 0 UNION ALL SELECT value + 1 FROM counter WHERE value < 299 \
         ) \
         INSERT INTO project (project_id, display_name, directory, mux_session_name) \
         SELECT 'Q' || char(65 + value / 26) || char(65 + value % 26), 'Bulk ' || value, \
             '/bulk/' || value, 'bulk-' || value \
         FROM counter",
    )
    .await;
    gus.execute_statement("UPDATE profile SET name = 'renamed' WHERE name = 'work'")
        .await;
    relay.route("gus", gus.server.port());
    tower.sync().await;

    assert_eq!(tower.wait_for(TABLET_LAYOUTS, &0_i64).await, 0);
    assert_eq!(tower.wait_for(RENAMED_PROFILES, &1_i64).await, 1);
    // Long enough for gus to pull anything the tower stamped back.
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(gus.scalar::<i64>(RENAMED_PROFILES).await, 1);
    assert_eq!(gus.scalar::<i64>(WORK_PROFILES).await, 0);
}

/// A page this box cannot apply reads as refused with the reason, not as a peer it cannot reach.
#[tokio::test]
async fn a_page_this_box_fails_to_apply_shows_as_refused_with_why() {
    let relay = Relay::start().await;
    let (tower, gus) = peers(&relay).await;
    gus.execute_statement(
        "CREATE TRIGGER refuse_cursor BEFORE UPDATE ON replica_peer \
         BEGIN SELECT RAISE(ABORT, 'the cursor is held for the test'); END",
    )
    .await;
    set_file_icon_theme(&tower, pb::FileIconTheme::Material).await;
    gus.sync().await;

    let deadline = Instant::now() + STREAM_WAIT_MAX;
    let state = loop {
        let state = gus
            .replication()
            .await
            .peers
            .into_iter()
            .find(|peer| peer.machine == "tower")
            .and_then(|peer| peer.state);
        if matches!(
            state,
            Some(pb::workspace_peer_replication::State::Refused(_))
        ) || Instant::now() > deadline
        {
            break state;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    assert!(
        matches!(
            &state,
            Some(pb::workspace_peer_replication::State::Refused(reason))
                if reason.contains("applying its records failed")
                    && reason.contains("the cursor is held for the test")
        ),
        "{state:?}"
    );
}
