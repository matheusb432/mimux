#![cfg(unix)]
#![allow(clippy::unwrap_used, reason = "test setup and assertions")]

//! Serves the tasks module from a real server: pwf's own clients on the local socket, and the
//! first start's import of pwf-server's database with the versions its replication gave each row.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use pwf_wire::pb;
use tonic::{service::interceptor::InterceptedService, transport::Channel};

use crate::support;

/// A hermetic server's data home in `root`, migrated.
fn data_home(root: &Path) -> PathBuf {
    let data_home = root.join(".run/dev-state/data");
    support::migrate_data_home(&data_home);
    data_home
}

fn spawn(root: &Path) -> support::ServerProcess {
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
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap()
    })
}

/// Marks each request with pwf's release, as pwf's clients do.
#[derive(Clone, Copy)]
struct PwfRelease;

impl tonic::service::Interceptor for PwfRelease {
    fn call(
        &mut self,
        mut request: tonic::Request<()>,
    ) -> Result<tonic::Request<()>, tonic::Status> {
        request.metadata_mut().insert(
            "pwf-client-version",
            tonic::metadata::MetadataValue::from_static("0.1.0"),
        );
        Ok(request)
    }
}

type ProjectClient =
    pb::project_service_client::ProjectServiceClient<InterceptedService<Channel, PwfRelease>>;

async fn projects(root: &Path, server: &support::ServerProcess) -> ProjectClient {
    pb::project_service_client::ProjectServiceClient::with_interceptor(
        support::connect_local(root, server.port()).await,
        PwfRelease,
    )
}

async fn database(data_home: &Path) -> sqlx::SqlitePool {
    sqlx::SqlitePool::connect_with(
        sqlx::sqlite::SqliteConnectOptions::new()
            .filename(mimux_infra::db::database_path_in(data_home))
            .read_only(true),
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn pwfs_clients_reach_the_tasks_module_on_the_local_socket_and_the_listener_refuses_them_unauthenticated()
 {
    let root = tempfile::tempdir().unwrap();
    let data_home = data_home(root.path());
    support::seed_tasks(
        &data_home,
        "ALP",
        &root.path().join("tasks"),
        &[("ALP-0001", "draw the chart")],
    );
    let server = spawn(root.path());

    let health = tonic_health::pb::health_client::HealthClient::new(
        support::connect_local(root.path(), server.port()).await,
    )
    .check(tonic_health::pb::HealthCheckRequest {
        service: String::new(),
    })
    .await
    .unwrap();
    assert_eq!(
        health.metadata().get("pwf-server-version").unwrap(),
        "0.1.0"
    );
    assert_eq!(
        health.into_inner().status,
        tonic_health::pb::health_check_response::ServingStatus::Serving as i32
    );
    let mut client = projects(root.path(), &server).await;
    let projects = client
        .list_projects(pb::ListProjectsRequest {
            status: pb::ProjectStatusFilter::IncludingPaused as i32,
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(
        projects
            .projects
            .iter()
            .map(|project| project.id.as_str())
            .collect::<Vec<_>>(),
        ["ALP"]
    );
    let unauthenticated =
        tonic::transport::Endpoint::from_shared(format!("http://127.0.0.1:{}", server.port()))
            .unwrap()
            .connect()
            .await
            .unwrap();
    let refused = pb::project_service_client::ProjectServiceClient::with_interceptor(
        unauthenticated,
        PwfRelease,
    )
    .list_projects(pb::ListProjectsRequest {
        status: pb::ProjectStatusFilter::IncludingPaused as i32,
    })
    .await
    .unwrap_err();
    assert_eq!(refused.code(), tonic::Code::Unauthenticated, "{refused:?}");
}

#[tokio::test]
async fn the_first_start_imports_pwf_servers_database_with_its_versions() {
    let root = tempfile::tempdir().unwrap();
    let data_home = data_home(root.path());
    let legacy = data_home.join("pwf").join("pwf.sqlite3");
    std::fs::create_dir_all(legacy.parent().unwrap()).unwrap();
    let pool = sqlx::SqlitePool::connect_with(
        sqlx::sqlite::SqliteConnectOptions::new()
            .filename(&legacy)
            .create_if_missing(true),
    )
    .await
    .unwrap();
    sqlx::raw_sql(sqlx::AssertSqlSafe(include_str!("fixtures/pwf-legacy.sql")))
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;
    let server = spawn(root.path());
    let listed = projects(root.path(), &server)
        .await
        .list_projects(pb::ListProjectsRequest {
            status: pb::ProjectStatusFilter::IncludingPaused as i32,
        })
        .await
        .unwrap()
        .into_inner();
    assert!(!legacy.exists());
    assert!(data_home.join("pwf").join("pwf.sqlite3.imported").exists());
    // The project registered in core's project list under its pwf title.
    assert!(
        listed
            .projects
            .iter()
            .any(|project| project.id == "FOO" && project.title == "foo"),
        "FOO is listed under its pwf title: {listed:?}"
    );

    let database = database(&data_home).await;
    let waiting: i64 = sqlx::query_scalar("SELECT count(*) FROM tasks_legacy_projects")
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(waiting, 0);
    let versions: Vec<(String, String, i64, String, bool)> = sqlx::query_as(
        "SELECT kind, key, version_hlc, version_machine, deleted FROM replica_record \
         WHERE kind GLOB 'tasks.*' ORDER BY kind, key",
    )
    .fetch_all(&database)
    .await
    .unwrap();
    let imported = |kind: &str, key: &str| {
        versions
            .iter()
            .find(|(held_kind, held_key, ..)| held_kind == kind && held_key == key)
            .map(|(_, _, hlc, machine, deleted)| (*hlc, machine.clone(), *deleted))
    };
    assert_eq!(
        imported("tasks.project", "FOO"),
        Some((117_641_746_720_489_472, "gus".into(), false))
    );
    assert_eq!(
        imported("tasks.task_group", "FOO/gone"),
        Some((117_641_746_720_489_476, "gus".into(), true))
    );
    assert_eq!(imported("tasks.project_pause", "FOO"), None);
    assert!(imported("tasks.task_number", "FOO").is_some());
    let changes: i64 = sqlx::query_scalar("SELECT count(*) FROM tasks_task_changes")
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(changes, 1);
}

#[tokio::test]
async fn the_browser_stream_follows_task_changes() {
    let root = tempfile::tempdir().unwrap();
    let data_home = data_home(root.path());
    support::seed_tasks(&data_home, "ALP", &root.path().join("tasks"), &[]);
    let server = spawn(root.path());
    let mut changes = support::streaming::Updates::<pb::WatchTaskChangesResponse>::new(
        support::open_stream(
            server.port(),
            mimux_wire::pb::stream_open::Request::TaskChanges(
                mimux_wire::pb::WatchTaskChangesStreamRequest { after_seq: None },
            ),
        )
        .await,
    );

    let created = pb::task_service_client::TaskServiceClient::with_interceptor(
        support::connect_local(root.path(), server.port()).await,
        PwfRelease,
    )
    .create_task(pb::CreateTaskRequest {
        project_id: "ALP".into(),
        content: Some(pb::create_task_request::Content::Shorthand(
            "draw the chart".into(),
        )),
        ..Default::default()
    })
    .await
    .unwrap()
    .into_inner();

    let batch = tokio::time::timeout(Duration::from_secs(30), next_change_batch(&mut changes))
        .await
        .unwrap();
    assert!(
        batch
            .changes
            .iter()
            .any(|change| change.task_id == created.id),
        "{batch:?}"
    );
}

async fn next_change_batch(
    changes: &mut support::streaming::Updates<pb::WatchTaskChangesResponse>,
) -> pb::TaskChangeBatch {
    loop {
        let response = changes.message().await.unwrap().unwrap();
        if let Some(pb::watch_task_changes_response::Event::Changes(batch)) = response.event {
            return batch;
        }
    }
}
