#![allow(clippy::unwrap_used, reason = "test setup and assertions")]

//! The git module mimux-server hosts: gtl's local socket for gtl's own clients, its services on
//! the application's authenticated listener, and the import of gtl-server's own database.

use std::{path::Path, process::Stdio, time::Duration};

use gtl_wire::v1::{self, project_service_client::ProjectServiceClient};
use tonic_health::pb::{
    HealthCheckRequest, health_check_response::ServingStatus, health_client::HealthClient,
};

use crate::support;

/// The frozen gtl-server release's schema, which gtl-infra's legacy import tests also read.
const LEGACY_SCHEMA: &str =
    include_str!("../../gtl-infra/src/app_state/legacy_import/legacy_schema.sql");

fn git_data_root(root: &Path) -> std::path::PathBuf {
    root.join(".run/dev-state/data/git-tools")
}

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

async fn local_projects(root: &Path) -> ProjectServiceClient<tonic::transport::Channel> {
    let endpoint = gtl_server::LocalEndpoint::from_root(git_data_root(root)).unwrap();
    let channel = endpoint
        .connect(Duration::from_secs(5), Duration::from_secs(30))
        .await
        .unwrap();
    ProjectServiceClient::new(channel)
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
async fn gtl_clients_reach_the_module_on_their_socket_and_the_listener_serves_it_authenticated() {
    let root = tempfile::tempdir().unwrap();
    let server = hermetic_server(root.path());
    let project_directory = root.path().join("project");
    std::fs::create_dir(&project_directory).unwrap();

    local_projects(root.path())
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
    local_projects(root.path())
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

#[tokio::test]
async fn the_first_start_imports_gtl_servers_database_and_keeps_it_renamed() {
    let root = tempfile::tempdir().unwrap();
    let data_root = git_data_root(root.path());
    std::fs::create_dir_all(&data_root).unwrap();
    let project_directory = root.path().join("project");
    std::fs::create_dir(&project_directory).unwrap();
    let legacy = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            sqlx::sqlite::SqliteConnectOptions::new()
                .filename(data_root.join("gtl.db"))
                .create_if_missing(true),
        )
        .await
        .unwrap();
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "{LEGACY_SCHEMA}
         INSERT INTO project_sources (source_id, source_kind, source_value)
         VALUES (1, 'directory', '{}');
         INSERT INTO projects (id, source_id, title) VALUES ('OLD', 1, 'Before the import');",
        project_directory.display()
    )))
    .execute(&legacy)
    .await
    .unwrap();
    legacy.close().await;

    let _server = hermetic_server(root.path());

    let listed = local_projects(root.path())
        .await
        .list_active_projects(v1::ListActiveProjectsRequest {})
        .await
        .unwrap()
        .into_inner();
    let database = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(sqlx::sqlite::SqliteConnectOptions::new().filename(
            mimux_infra::db::database_path_in(&root.path().join(".run/dev-state/data")),
        ))
        .await
        .unwrap();
    // The project registered in core's project list under its gtl title, its settings kept.
    let registered: (String, String) = sqlx::query_as(
        "SELECT project.display_name, settings.comparison_branch FROM project \
         JOIN git_project_settings AS settings ON settings.project_id = project.project_id \
         WHERE project.project_id = 'OLD'",
    )
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(registered, ("Before the import".into(), "main".into()));
    let waiting: i64 = sqlx::query_scalar("SELECT count(*) FROM git_legacy_projects")
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(waiting, 0);
    assert!(
        format!("{listed:?}").contains("OLD"),
        "the registered project is listed: {listed:?}"
    );
    assert!(!data_root.join("gtl.db").exists());
    assert!(data_root.join("gtl.db.imported").exists());
}
