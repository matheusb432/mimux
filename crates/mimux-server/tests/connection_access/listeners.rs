//! What a server's listeners admit: unpaired clients, page start reports, LAN listener changes,
//! and single-use stream tickets.

use std::process::Stdio;

use super::{anonymous_client, spawn_hermetic};
use crate::support;

#[tokio::test]
async fn unpaired_clients_see_the_wire_contract_but_cannot_open_terminal_connections() {
    let workspace = tempfile::tempdir().unwrap();
    support::migrate_data_home(&workspace.path().join(".run/dev-state/data"));
    let server = support::spawn_on_free_port(|port| {
        support::server_command(workspace.path(), &[])
            .args(["--hermetic", "--port", &port.to_string()])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap()
    });
    let error = anonymous_client(server.port())
        .await
        .open_stream_connection(mimux_wire::pb::OpenStreamConnectionRequest {})
        .await
        .unwrap_err();
    assert_eq!(error.code(), tonic::Code::Unauthenticated);
    let error = anonymous_client(server.port())
        .await
        .get_pairing_status(mimux_wire::pb::GetPairingStatusRequest {
            credential: "000000".to_owned(),
        })
        .await
        .unwrap_err();
    assert_eq!(error.code(), tonic::Code::Unauthenticated);
    let error = anonymous_client(server.port())
        .await
        .report_client_start(client_start_report())
        .await
        .unwrap_err();
    assert_eq!(error.code(), tonic::Code::Unauthenticated);
    let authentication = anonymous_client(server.port())
        .await
        .get_connection_authentication(mimux_wire::pb::GetConnectionAuthenticationRequest {})
        .await
        .unwrap()
        .into_inner();
    assert!(!authentication.authenticated);
    assert_eq!(
        authentication.machine_name, None,
        "an unpaired caller learns no machine name"
    );
    assert_eq!(authentication.wire_contract, mimux_wire::WIRE_CONTRACT);
    assert_eq!(
        authentication.upload_size_bytes_max,
        Some(mimux_models::UploadFileBytes::SIZE_BYTES_MAX_U64),
        "launches read the upload limit from the authentication check"
    );
}

#[tokio::test]
async fn a_service_path_no_route_answers_is_refused_without_a_credential() {
    let workspace = tempfile::tempdir().unwrap();
    support::migrate_data_home(&workspace.path().join(".run/dev-state/data"));
    let server = spawn_hermetic(workspace.path());
    let response = reqwest::Client::new()
        .post(format!(
            "http://127.0.0.1:{}/future.v1.UnknownService/Method",
            server.port()
        ))
        .header("content-type", "application/grpc-web+proto")
        .body(vec![0_u8; 5])
        .send()
        .await
        .unwrap();
    assert_eq!(
        response
            .headers()
            .get("grpc-status")
            .and_then(|status| status.to_str().ok()),
        Some((tonic::Code::Unauthenticated as i32).to_string().as_str()),
        "{response:?}"
    );
}

#[tokio::test]
async fn lan_changes_preserve_loopback_and_refuse_occupied_ports() {
    use mimux_wire::pb::{connection_service_client::ConnectionServiceClient, *};
    let workspace = tempfile::tempdir().unwrap();
    let data_home = workspace.path().join(".run/dev-state/data");
    support::migrate_data_home(&data_home);
    let server = support::spawn_on_free_port(|port| {
        support::server_command(workspace.path(), &[])
            .args(["--hermetic", "--port", &port.to_string()])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap()
    });
    let mut client = ConnectionServiceClient::new(support::connect(server.port()).await);
    let status = client
        .get_connection_status(GetConnectionStatusRequest {})
        .await
        .unwrap()
        .into_inner();
    assert!(!status.lan.unwrap().enabled);
    let occupied = tokio::net::TcpListener::bind("0.0.0.0:0").await.unwrap();
    let port = occupied.local_addr().unwrap().port();
    assert_eq!(
        client
            .enable_lan_access(EnableLanAccessRequest {
                port: Some(u32::from(port))
            })
            .await
            .unwrap_err()
            .code(),
        tonic::Code::Unavailable
    );
    drop(occupied);
    client
        .enable_lan_access(EnableLanAccessRequest {
            port: Some(u32::from(port)),
        })
        .await
        .unwrap();
    let enabled = client
        .get_connection_status(GetConnectionStatusRequest {})
        .await
        .unwrap()
        .into_inner()
        .lan
        .unwrap();
    assert!(enabled.enabled);
    assert_eq!(enabled.port, u32::from(port));
    let mut lan = ConnectionServiceClient::new(support::connect(port).await);
    assert!(
        lan.get_connection_authentication(GetConnectionAuthenticationRequest {})
            .await
            .unwrap()
            .into_inner()
            .authenticated
    );
    client
        .enable_lan_access(EnableLanAccessRequest { port: None })
        .await
        .unwrap();
    let server = server.restart(|port| {
        support::server_command(workspace.path(), &[])
            .args(["--hermetic", "--port", &port.to_string()])
            .args(support::WEBTRANSPORT_PORT_EPHEMERAL_ARGS)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap()
    });
    let mut client = ConnectionServiceClient::new(support::connect(server.port()).await);
    let restored = client
        .get_connection_status(GetConnectionStatusRequest {})
        .await
        .unwrap()
        .into_inner()
        .lan
        .unwrap();
    assert!(restored.enabled);
    assert_eq!(restored.port, enabled.port);
    client
        .disable_lan_access(DisableLanAccessRequest {})
        .await
        .unwrap();
    let disabled = client
        .get_connection_status(GetConnectionStatusRequest {})
        .await
        .unwrap()
        .into_inner()
        .lan
        .unwrap();
    assert!(!disabled.enabled);
    assert!(
        tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .is_err()
    );
}

fn client_start_report() -> mimux_wire::pb::ReportClientStartRequest {
    use mimux_models::connections::client_start::{
        ClientStart, PageNavigation, PageRestartReason, PreviousPageEnd,
    };
    ClientStart {
        navigation: PageNavigation::Reload,
        previous_page_end: PreviousPageEnd::Vanished,
        restart_reason: Some(PageRestartReason::ConnectionRestored),
    }
    .into()
}

#[tokio::test]
async fn a_page_start_report_reaches_the_server_log() {
    let workspace = tempfile::tempdir().unwrap();
    support::migrate_data_home(&workspace.path().join(".run/dev-state/data"));
    let server = spawn_hermetic(workspace.path());
    mimux_wire::pb::connection_service_client::ConnectionServiceClient::new(
        support::connect(server.port()).await,
    )
    .report_client_start(client_start_report())
    .await
    .unwrap();

    let logged = logged_client_start(workspace.path()).await.unwrap();
    assert_eq!(logged["navigation"], "Reload");
    assert_eq!(logged["previous_page_end"], "Vanished");
    assert_eq!(logged["restart_reason"], "Some(ConnectionRestored)");
}

/// Waits for the hermetic server's log to record a page start, returning its fields.
async fn logged_client_start(workspace: &std::path::Path) -> Option<serde_json::Value> {
    let log = workspace.join(".run/dev-state/logs/mimux-server.jsonl");
    let event = support::logged_event(&log, |event| {
        event["fields"]["message"] == "client page started"
    })
    .await?;
    Some(event["fields"].clone())
}

#[tokio::test]
async fn stream_tickets_reject_reuse_wrong_origin_and_wrong_certificate() {
    use futures_util::StreamExt as _;
    use mimux_wire::pb::*;
    use support::streaming::StreamConnection;
    let workspace = tempfile::tempdir().unwrap();
    support::migrate_data_home(&workspace.path().join(".run/dev-state/data"));
    let server = spawn_hermetic(workspace.path());
    let origin = format!("http://127.0.0.1:{}", server.port());
    let mut client = connection_service_client::ConnectionServiceClient::new(
        support::connect(server.port()).await,
    );
    let bootstrap = client
        .open_stream_connection(OpenStreamConnectionRequest {})
        .await
        .unwrap()
        .into_inner();
    let connection = StreamConnection::connect(bootstrap.clone(), &origin)
        .await
        .unwrap();
    assert!(StreamConnection::connect(bootstrap, &origin).await.is_err());
    let wrong_origin = client
        .open_stream_connection(OpenStreamConnectionRequest {})
        .await
        .unwrap()
        .into_inner();
    assert!(
        StreamConnection::connect(wrong_origin, "https://attacker.invalid")
            .await
            .is_err()
    );
    let mut wrong_certificate = client
        .open_stream_connection(OpenStreamConnectionRequest {})
        .await
        .unwrap()
        .into_inner();
    wrong_certificate.certificate_hashes = vec![vec![0; 32]];
    assert!(
        StreamConnection::connect(wrong_certificate, &origin)
            .await
            .is_err()
    );
    let mut ipv6 = client
        .open_stream_connection(OpenStreamConnectionRequest {})
        .await
        .unwrap()
        .into_inner();
    let mut url = url::Url::parse(&ipv6.url).unwrap();
    url.set_host(Some("[::1]")).unwrap();
    ipv6.url = url.into();
    let ipv6_connection = StreamConnection::connect(ipv6, &origin).await.unwrap();
    let mut ipv6_activity = ipv6_connection
        .open(stream_open::Request::Activity(true))
        .await
        .unwrap();
    assert!(matches!(ipv6_activity.next().await, Some(Ok(_))));
    // A failed second connection must not interrupt streams on the authenticated session.
    let mut activity = connection
        .open(stream_open::Request::Activity(true))
        .await
        .unwrap();
    assert!(matches!(activity.next().await, Some(Ok(_))));
}
