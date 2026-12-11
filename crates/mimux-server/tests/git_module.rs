#![allow(clippy::unwrap_used, reason = "test setup and assertions")]

//! The git module mimux-server hosts: its services on the local socket for gtl's own clients and
//! on the application's authenticated listener.

use std::{path::Path, process::Stdio, time::Duration};

use gtl_wire::v1::{self, project_service_client::ProjectServiceClient};
use tonic_health::pb::{
    HealthCheckRequest, health_check_response::ServingStatus, health_client::HealthClient,
};

use crate::support;

fn hermetic_server(root: &Path) -> support::ServerProcess {
    support::migrate_data_home(&root.join(".run/dev-state/data"));
    support::spawn_on_free_port(|port| {
        support::server_command(root, &[])
            .args([
                "--hermetic",
                "--port",
                &port.to_string(),
                "--interface",
                "127.0.0.1",
            ])
            .args(support::WEBTRANSPORT_PORT_EPHEMERAL_ARGS)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap()
    })
}

async fn local_projects(
    root: &Path,
    server: &support::ServerProcess,
) -> ProjectServiceClient<tonic::transport::Channel> {
    ProjectServiceClient::new(support::connect_local(root, server.port()).await)
}

fn project_request(id: &str, title: &str, directory: &Path) -> v1::CreateProjectRequest {
    v1::CreateProjectRequest {
        project_id: id.into(),
        project: Some(v1::ProjectCreation {
            title: title.into(),
            source: Some(v1::ProjectSource {
                source: Some(v1::project_source::Source::Directory(v1::DirectorySource {
                    path: directory.to_string_lossy().into_owned(),
                })),
            }),
            git_remote: None,
            color: None,
            groups: Vec::new(),
            include_in_full_export: None,
        }),
    }
}

#[tokio::test]
async fn gtl_clients_reach_the_module_on_the_local_socket_and_the_listener_serves_it_authenticated()
{
    let root = tempfile::tempdir().unwrap();
    let server = hermetic_server(root.path());
    let project_directory = root.path().join("project");
    std::fs::create_dir(&project_directory).unwrap();

    local_projects(root.path(), &server)
        .await
        .create_project(project_request("EX", "Example", &project_directory))
        .await
        .unwrap();

    let health = HealthClient::new(support::connect(server.port()).await)
        .check(HealthCheckRequest {
            service: "gtl.v1.ProjectService".into(),
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(health.status, ServingStatus::Serving as i32);
    let listed = ProjectServiceClient::new(support::connect(server.port()).await)
        .list_active_projects(v1::ListActiveProjectsRequest {})
        .await
        .unwrap()
        .into_inner();
    assert_eq!(
        listed
            .projects
            .iter()
            .map(|project| project.id.as_str())
            .collect::<Vec<_>>(),
        ["EX"]
    );
    let core = mimux_wire::pb::project_service_client::ProjectServiceClient::new(
        support::connect(server.port()).await,
    )
    .list_projects(mimux_wire::pb::ListProjectsRequest {})
    .await
    .unwrap()
    .into_inner()
    .projects;
    assert!(
        core.iter().any(|project| project.id == "EX"),
        "the git module registers its projects in core's list"
    );
    let unauthenticated =
        tonic::transport::Endpoint::from_shared(format!("http://127.0.0.1:{}", server.port()))
            .unwrap()
            .connect()
            .await
            .unwrap();
    let refused = ProjectServiceClient::new(unauthenticated)
        .list_active_projects(v1::ListActiveProjectsRequest {})
        .await
        .unwrap_err();
    assert_eq!(refused.code(), tonic::Code::Unauthenticated, "{refused:?}");
}

#[tokio::test]
async fn the_browser_stream_follows_the_branch_state_of_the_modules_projects() {
    let root = tempfile::tempdir().unwrap();
    let server = hermetic_server(root.path());
    let project_directory = root.path().join("project");
    std::fs::create_dir(&project_directory).unwrap();
    local_projects(root.path(), &server)
        .await
        .create_project(project_request("EX", "Example", &project_directory))
        .await
        .unwrap();

    let mut branches = support::streaming::Updates::<v1::WatchProjectBranchesResponse>::new(
        support::open_stream(
            server.port(),
            mimux_wire::pb::stream_open::Request::GitBranches(
                mimux_wire::pb::WatchGitBranchesRequest {},
            ),
        )
        .await,
    );
    let state = tokio::time::timeout(Duration::from_secs(30), branches.message())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let project = state
        .projects
        .iter()
        .find(|project| project.project_id == "EX")
        .unwrap();
    assert!(
        matches!(
            project.checkout,
            Some(v1::project_branches::Checkout::Absent(_))
        ),
        "{project:?}"
    );
}
