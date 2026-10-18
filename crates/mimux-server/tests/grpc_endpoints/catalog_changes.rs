use std::time::Duration;

use mimux_wire::pb;

use super::*;

async fn next_catalog_changes(
    stream: &mut support::streaming::ClientStream,
) -> pb::WatchCatalogChangesResponse {
    tokio::time::timeout(Duration::from_secs(3), stream.message())
        .await
        .unwrap()
        .unwrap()
        .unwrap()
}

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
        pb::stream_open::Request::CatalogChanges(pb::WatchCatalogChangesRequest {}),
    )
    .await;
    assert_eq!(
        next_catalog_changes(&mut stream).await,
        pb::WatchCatalogChangesResponse {
            profiles: true,
            projects: true,
            terminal_configuration: true,
        }
    );

    projects
        .create_project(support::create_project_request(&support::new_project(
            "TST",
            "Test",
            home.path().join("test"),
            "test",
        )))
        .await
        .unwrap();
    assert_eq!(
        next_catalog_changes(&mut stream).await,
        pb::WatchCatalogChangesResponse {
            projects: true,
            ..pb::WatchCatalogChangesResponse::default()
        }
    );

    profiles
        .add_profile_projects(AddProfileProjectsRequest {
            profile_id,
            project_ids: vec!["TST".to_owned()],
        })
        .await
        .unwrap();
    let profiles_only = pb::WatchCatalogChangesResponse {
        profiles: true,
        ..pb::WatchCatalogChangesResponse::default()
    };
    assert_eq!(next_catalog_changes(&mut stream).await, profiles_only);

    tabs.open_profile_terminal_tab(pb::OpenProfileTerminalTabRequest {
        host: None,
        profile_id,
        session_name: "test".to_owned(),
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
        pb::WatchCatalogChangesResponse {
            terminal_configuration: true,
            ..pb::WatchCatalogChangesResponse::default()
        },
        "saved tabs follow their own stream, so opening one names no catalog"
    );

    profiles
        .set_active_profile(SetActiveProfileRequest { profile_id })
        .await
        .unwrap();
    assert_eq!(next_catalog_changes(&mut stream).await, profiles_only);
}
