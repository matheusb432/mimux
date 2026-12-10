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

/// Turns LAN access on for the server at `port`, at a free LAN port, which it returns once the
/// LAN listener reports `address` at it; [the network lab](support::network_lab) says when it does.
#[cfg(target_os = "linux")]
async fn enable_lan_access_at(port: u16, address: std::net::Ipv4Addr) -> u16 {
    use mimux_wire::pb::{
        EnableLanAccessRequest, GetConnectionStatusRequest,
        connection_service_client::ConnectionServiceClient,
    };
    const REPORT_WAIT_MAX: std::time::Duration = std::time::Duration::from_secs(5);
    let lan_port = std::net::TcpListener::bind("0.0.0.0:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let mut client = ConnectionServiceClient::new(support::connect(port).await);
    client
        .enable_lan_access(EnableLanAccessRequest {
            port: Some(u32::from(lan_port)),
        })
        .await
        .unwrap();
    let origin = format!("http://{address}:{lan_port}");
    let deadline = std::time::Instant::now() + REPORT_WAIT_MAX;
    loop {
        let reported = client
            .get_connection_status(GetConnectionStatusRequest {})
            .await
            .unwrap()
            .into_inner()
            .lan
            .unwrap()
            .ip_origins;
        if reported.contains(&origin) {
            return lan_port;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the LAN listener reported {reported:?}, not {origin}, within {REPORT_WAIT_MAX:?}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
}

/// Runs `work` to its end on a thread inside `lab_box`, as a program on that box does.
#[cfg(target_os = "linux")]
fn run_on<T: Send>(
    lab_box: &support::network_lab::LabBox,
    work: impl Future<Output = T> + Send,
) -> T {
    lab_box.run(|| {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(work)
    })
}

/// A request from a page at `origin`.
#[cfg(target_os = "linux")]
fn from_page<T>(message: T, origin: &str) -> tonic::Request<T> {
    let mut request = tonic::Request::new(message);
    request
        .metadata_mut()
        .insert("origin", origin.parse().unwrap());
    request
}
