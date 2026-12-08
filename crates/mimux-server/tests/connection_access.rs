#![cfg(test)]

//! Drives pairing, credentials, listeners, and stream tickets through hermetic servers.

use std::process::Stdio;

use mimux_models::connections::PairingState;

use crate::support;

mod client_events;
mod connection_heartbeat;
mod device_lock;
mod feed_compression;
mod listeners;
mod origins;
mod pairing;
mod pairing_watch;

async fn anonymous_client(
    port: u16,
) -> mimux_wire::pb::connection_service_client::ConnectionServiceClient<tonic::transport::Channel> {
    let channel = tonic::transport::Endpoint::from_shared(format!("http://127.0.0.1:{port}"))
        .unwrap()
        .connect()
        .await
        .unwrap();
    mimux_wire::pb::connection_service_client::ConnectionServiceClient::new(channel)
}

fn spawn_hermetic(workspace: &std::path::Path) -> support::ServerProcess {
    support::spawn_on_free_port(|port| {
        support::server_command(workspace, &[])
            .args(["--hermetic", "--port", &port.to_string()])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap()
    })
}

fn restart_hermetic(
    server: support::ServerProcess,
    workspace: &std::path::Path,
) -> support::ServerProcess {
    server.restart(|port| {
        support::server_command(workspace, &[])
            .args(["--hermetic", "--port", &port.to_string()])
            .args(support::WEBTRANSPORT_PORT_EPHEMERAL_ARGS)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap()
    })
}

fn pairing_state(status: Option<mimux_wire::pb::PairingStatus>) -> PairingState {
    PairingState::try_from(status.unwrap()).unwrap()
}

fn host_request<T>(
    message: T,
    credential: &mimux_models::connections::ConnectionCredential,
) -> tonic::Request<T> {
    let mut request = tonic::Request::new(message);
    request.metadata_mut().insert(
        "authorization",
        format!("Bearer {}", credential.expose()).parse().unwrap(),
    );
    request
}
