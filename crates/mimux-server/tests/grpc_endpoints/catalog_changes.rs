use std::time::Duration;

use mimux_wire::pb;

use super::*;

/// The catalogs the next response names, as (profiles, projects, terminal configuration), and
/// the revisions it carries.
async fn next_named(
    stream: &mut support::streaming::ClientStream,
) -> ((bool, bool, bool), pb::CatalogRevisions) {
    let response: pb::WatchCatalogChangesResponse =
        tokio::time::timeout(Duration::from_secs(3), stream.message())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
    (
        (
            response.profiles,
            response.projects,
            response.terminal_configuration,
        ),
        response.revisions.unwrap(),
    )
}

async fn next_catalog_changes(stream: &mut support::streaming::ClientStream) -> (bool, bool, bool) {
    next_named(stream).await.0
}

const EVERY: (bool, bool, bool) = (true, true, true);
const PROFILES: (bool, bool, bool) = (true, false, false);
const PROJECTS: (bool, bool, bool) = (false, true, false);
const TERMINAL_CONFIGURATION: (bool, bool, bool) = (false, false, true);
const NONE: (bool, bool, bool) = (false, false, false);

#[tokio::test]
async fn catalog_changes_name_the_catalogs_each_committed_change_touches() {
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let channel = connect(server.port()).await;
    let mut profiles = ProfileServiceClient::new(channel.clone());
    let mut projects = ProjectServiceClient::new(channel.clone());
    let mut tabs = pb::profile_terminal_tab_service_client::ProfileTerminalTabServiceClient::new(
        channel.clone(),
    );
    let mut terminal_actions = TerminalActionServiceClient::new(channel);
    let profile_id = profiles
        .ensure_active_profile(pb::EnsureActiveProfileRequest {})
        .await
        .unwrap()
        .into_inner()
        .profile_id;
    let mut stream = support::open_stream(
        server.port(),
        pb::stream_open::Request::CatalogChanges(pb::WatchCatalogChangesRequest::default()),
    )
    .await;
    assert_eq!(next_catalog_changes(&mut stream).await, EVERY);

    projects
        .create_project(support::create_project_request(&support::new_project(
            "TST",
            "Test",
            home.path().join("test"),
            "test",
        )))
        .await
        .unwrap();
    assert_eq!(next_catalog_changes(&mut stream).await, PROJECTS);

    profiles
        .add_profile_projects(AddProfileProjectsRequest {
            profile_id,
            project_ids: vec!["TST".to_owned()],
        })
        .await
        .unwrap();
    assert_eq!(next_catalog_changes(&mut stream).await, PROFILES);

    tabs.open_profile_terminal_tab(pb::OpenProfileTerminalTabRequest {
        host: None,
        profile_id,
        session_name: "test".to_owned(),
        insert_after: None,
    })
    .await
    .unwrap();
    terminal_actions
        .create_terminal_action(CreateTerminalActionRequest {
            configuration: Some(text_configuration(None, "ls", true)),
        })
        .await
        .unwrap();
    assert_eq!(
        next_catalog_changes(&mut stream).await,
        TERMINAL_CONFIGURATION,
        "saved tabs follow their own stream, so opening one names no catalog"
    );

    profiles
        .set_active_profile(SetActiveProfileRequest { profile_id })
        .await
        .unwrap();
    assert_eq!(next_catalog_changes(&mut stream).await, PROFILES);
}

#[tokio::test]
async fn a_renamed_profile_moves_the_profile_catalog_and_leaves_its_tabs_stream_quiet() {
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let channel = connect(server.port()).await;
    let mut profiles = ProfileServiceClient::new(channel.clone());
    let mut tabs =
        pb::profile_terminal_tab_service_client::ProfileTerminalTabServiceClient::new(channel);
    ProjectServiceClient::new(connect(server.port()).await)
        .create_project(support::create_project_request(&support::new_project(
            "TST",
            "Test",
            home.path().join("test"),
            "test",
        )))
        .await
        .unwrap();
    let profile_id = profiles
        .create_profile(CreateProfileRequest {
            profile_name: "work".to_owned(),
        })
        .await
        .unwrap()
        .into_inner()
        .profile_id;
    profiles
        .add_profile_projects(AddProfileProjectsRequest {
            profile_id,
            project_ids: vec!["TST".to_owned()],
        })
        .await
        .unwrap();
    let mut catalogs = support::open_stream(
        server.port(),
        pb::stream_open::Request::CatalogChanges(pb::WatchCatalogChangesRequest::default()),
    )
    .await;
    assert_eq!(next_catalog_changes(&mut catalogs).await, EVERY);
    let mut tabs_stream = support::open_stream(
        server.port(),
        pb::stream_open::Request::ProfileTabs(pb::WatchProfileTerminalTabsRequest {
            profile_id,
            held_fingerprint: None,
        }),
    )
    .await;
    assert_eq!(next_tab_count(&mut tabs_stream).await, 0);

    profiles
        .update_profile(UpdateProfileRequest {
            profile_id,
            changes: Some(ProfileChanges {
                name: Some("job".to_owned()),
                ..Default::default()
            }),
            update_mask: Some(FieldMask {
                paths: vec!["name".to_owned()],
            }),
            preconditions: Some(ProfilePreconditions {
                name: Some("work".to_owned()),
                ..Default::default()
            }),
        })
        .await
        .unwrap();
    assert_eq!(next_catalog_changes(&mut catalogs).await, PROFILES);

    tabs.open_profile_terminal_tab(pb::OpenProfileTerminalTabRequest {
        host: None,
        profile_id,
        session_name: "test".to_owned(),
        insert_after: None,
    })
    .await
    .unwrap();
    assert_eq!(
        next_tab_count(&mut tabs_stream).await,
        1,
        "the first update after the rename is the opened tab's"
    );
}

async fn next_tab_count(stream: &mut support::streaming::ClientStream) -> usize {
    let response: pb::WatchProfileTerminalTabsResponse =
        tokio::time::timeout(Duration::from_secs(3), stream.message())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
    response.tabs.unwrap().tabs.len()
}

#[tokio::test]
async fn reopened_catalog_streams_name_only_catalogs_changed_while_closed() {
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let mut projects = ProjectServiceClient::new(connect(server.port()).await);
    let reopen = |known: Option<pb::CatalogRevisions>, held_for_ms: Option<u64>| {
        support::open_stream(
            server.port(),
            pb::stream_open::Request::CatalogChanges(pb::WatchCatalogChangesRequest {
                known,
                held_for_ms,
            }),
        )
    };
    let (named, revisions) = next_named(&mut reopen(None, None).await).await;
    assert_eq!(
        named, EVERY,
        "a client that claims nothing reloads everything"
    );
    let mut stream = reopen(Some(revisions), None).await;
    assert_eq!(
        next_catalog_changes(&mut stream).await,
        NONE,
        "a client holding the latest revisions reloads nothing"
    );
    drop(stream);
    projects
        .create_project(support::create_project_request(&support::new_project(
            "TWO",
            "Two",
            home.path().join("two"),
            "two",
        )))
        .await
        .unwrap();
    let mut stream = reopen(Some(revisions), None).await;
    assert_eq!(next_catalog_changes(&mut stream).await, PROJECTS);
    let other_process = pb::CatalogRevisions {
        epoch: revisions.epoch.wrapping_add(1),
        ..revisions
    };
    let mut stream = reopen(Some(other_process), None).await;
    assert_eq!(next_catalog_changes(&mut stream).await, EVERY);
    let mut stream = reopen(None, Some(60_000)).await;
    assert_eq!(
        next_catalog_changes(&mut stream).await,
        EVERY,
        "a server younger than the client's catalogs cannot tell what changed before it started"
    );
}
