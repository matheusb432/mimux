use std::os::unix::fs::PermissionsExt as _;

use mimux_models::terminal_catalog::TerminalCatalog;
use mimux_wire::pb::{
    self, profile_service_client::ProfileServiceClient,
    project_service_client::ProjectServiceClient,
    terminal_session_service_client::TerminalSessionServiceClient,
};

use super::{common, support};

const FAKE_TMUX: &str = r#"#!/bin/sh
case "$1" in
  list-sessions)
    [ -f "$(dirname "$0")/fail-listing" ] && exit 2
    printf 'alpha:0\nalpha-1:0\nalpha-3:0\n' ;;
  *) exit 0 ;;
esac
"#;

#[tokio::test]
async fn catalog_reads_profile_membership_and_sessions_through_one_rpc() {
    let cwd = tempfile::tempdir().unwrap();
    let executables = tempfile::tempdir().unwrap();
    let tmux = executables.path().join("tmux");
    std::fs::write(&tmux, FAKE_TMUX).unwrap();
    std::fs::set_permissions(&tmux, std::fs::Permissions::from_mode(0o755)).unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server_with_mux(port, cwd.path(), "tmux", executables.path())
    });
    let channel = support::connect(server.port()).await;
    let mut projects = ProjectServiceClient::new(channel.clone());
    for (id, name) in [("ALP", "alpha"), ("ALO", "alpha-1"), ("BET", "beta")] {
        let path = cwd.path().join(name);
        std::fs::create_dir(&path).unwrap();
        projects
            .create_project(support::create_project_request(&support::new_project(
                id, id, path, name,
            )))
            .await
            .unwrap();
    }
    let mut profiles = ProfileServiceClient::new(channel.clone());
    let profile_id = profiles
        .create_profile(pb::CreateProfileRequest {
            profile_name: "work".to_owned(),
        })
        .await
        .unwrap()
        .into_inner()
        .profile_id;
    profiles
        .add_profile_projects(pb::AddProfileProjectsRequest {
            profile_id,
            project_ids: vec!["BET".to_owned(), "ALP".to_owned()],
        })
        .await
        .unwrap();
    let mut terminal = TerminalSessionServiceClient::new(channel);
    let catalog = TerminalCatalog::try_from(
        terminal
            .get_terminal_catalog(pb::GetTerminalCatalogRequest { profile_id })
            .await
            .unwrap()
            .into_inner(),
    )
    .unwrap();
    assert!(
        catalog
            .profiles
            .iter()
            .any(|profile| *profile.id().as_ref() == profile_id)
    );
    assert_eq!(
        catalog.remote_hosts,
        Vec::<mimux_models::RemoteHostSessions>::new()
    );
    assert_eq!(
        catalog
            .sessions
            .iter()
            .map(|row| (
                row.project.to_string(),
                row.session.to_string(),
                row.live,
                row.in_profile,
            ))
            .collect::<Vec<_>>(),
        [
            ("BET", "beta", false, true),
            ("BET", "beta-1", false, true),
            ("ALP", "alpha", true, true),
            ("ALP", "alpha-2", false, true),
            ("ALP", "alpha-3", true, true),
            ("ALO", "alpha-1", true, false),
            ("ALO", "alpha-1-1", false, false),
        ]
        .map(|(project, session, live, member)| (
            project.to_owned(),
            session.to_owned(),
            live,
            member
        )),
    );
    for (profile_id, code) in [
        (0, tonic::Code::InvalidArgument),
        (i64::MAX, tonic::Code::NotFound),
    ] {
        let error = terminal
            .get_terminal_catalog(pb::GetTerminalCatalogRequest { profile_id })
            .await
            .unwrap_err();
        assert_eq!(error.code(), code);
    }
    std::fs::write(executables.path().join("fail-listing"), "").unwrap();
    let error = terminal
        .get_terminal_catalog(pb::GetTerminalCatalogRequest { profile_id })
        .await
        .unwrap_err();
    assert_eq!(error.code(), tonic::Code::Unavailable);
}
