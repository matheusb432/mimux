#![cfg(unix)]
#![allow(clippy::unwrap_used, reason = "test setup and assertions")]

//! mimux-server's local socket, which serves core and every module to this user's own clients.

use std::path::Path;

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
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap()
    })
}

#[tokio::test]
async fn one_socket_serves_core_and_every_module_without_a_credential() {
    let root = tempfile::tempdir().unwrap();
    let data_home = root.path().join(".run/dev-state/data");
    let server = hermetic_server(root.path());

    let channel = support::connect_local(root.path(), server.port()).await;
    let mut health = HealthClient::new(channel.clone());
    for service in [
        "mimux.v1.ProjectService",
        "gtl.v1.ProjectService",
        "pwf.v1.TaskService",
    ] {
        let status = health
            .check(HealthCheckRequest {
                service: service.into(),
            })
            .await
            .unwrap()
            .into_inner()
            .status;
        assert_eq!(status, ServingStatus::Serving as i32, "{service}");
    }
    mimux_wire::pb::project_service_client::ProjectServiceClient::new(channel)
        .list_projects(mimux_wire::pb::ListProjectsRequest {})
        .await
        .unwrap();
    for legacy in ["git-tools/server/native-grpc.sock", "pwf/runtime/pwf.sock"] {
        assert!(!data_home.join(legacy).exists(), "{legacy}");
    }
}
