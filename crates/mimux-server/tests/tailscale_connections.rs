#![cfg(test)]
#![cfg(unix)]

use std::{path::Path, process::Stdio};

use mimux_wire::pb::{connection_service_client::ConnectionServiceClient, *};
use prost::Message as _;

use crate::support::{self, tailscale_installation::TailscaleInstallation};

#[tokio::test]
async fn tailscale_rpcs_configure_and_pair_an_existing_https_connection() {
    let installation = installation();
    let server = spawn(installation.path());
    let mut client = ConnectionServiceClient::new(support::connect(server.port()).await);
    assert_eq!(
        status(&mut client).await,
        tailscale_access::State::Available(true)
    );
    let origin = TAILSCALE_ORIGIN;
    let enabled = client
        .enable_tailscale_access(EnableTailscaleAccessRequest {})
        .await
        .unwrap()
        .into_inner()
        .access
        .unwrap()
        .state;
    assert_eq!(
        enabled,
        Some(tailscale_access::State::HttpsOrigin(origin.to_owned()))
    );
    assert_eq!(
        status(&mut client).await,
        tailscale_access::State::HttpsOrigin(origin.to_owned())
    );
    let grant = client
        .issue_pairing_credential(IssuePairingCredentialRequest {
            origin: origin.to_owned(),
            passcode: None,
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(grant.origin, origin);
    let mut phone = tailnet_client(server.port()).await;
    let mut request = tonic::Request::new(PairDeviceRequest {
        credential: grant.credential,
        label: "HTTPS phone".to_owned(),
        credential_in_response: true,
    });
    request
        .metadata_mut()
        .insert("origin", origin.parse().unwrap());
    let response = phone.pair_device(request).await.unwrap();
    let cookie = response
        .metadata()
        .get("set-cookie")
        .unwrap()
        .to_str()
        .unwrap();
    assert!(cookie.contains("; Secure"));
    assert!(cookie.contains("; HttpOnly; SameSite=Strict"));
    assert_https_device_access(&mut phone, &response.into_inner().device_credential).await;
    let devices = client
        .list_paired_devices(ListPairedDevicesRequest {})
        .await
        .unwrap()
        .into_inner()
        .devices;
    assert_eq!(devices[0].origin, origin);
    let disabled = client
        .disable_tailscale_access(DisableTailscaleAccessRequest {})
        .await
        .unwrap()
        .into_inner()
        .access
        .unwrap()
        .state;
    assert_eq!(disabled, Some(tailscale_access::State::Available(true)));
    assert_eq!(
        status(&mut client).await,
        tailscale_access::State::Available(true)
    );
    assert_eq!(
        client
            .issue_pairing_credential(IssuePairingCredentialRequest {
                origin: origin.to_owned(),
                passcode: None,
            })
            .await
            .unwrap_err()
            .code(),
        tonic::Code::FailedPrecondition
    );
    let calls = std::fs::read_to_string(installation.path().join("calls")).unwrap();
    assert!(
        calls
            .lines()
            .all(|call| call.starts_with(&format!("--port {} tailscale ", server.port())))
    );
}

async fn assert_https_device_access(
    phone: &mut ConnectionServiceClient<tonic::transport::Channel>,
    credential: &str,
) {
    phone
        .list_paired_devices(with_bearer(ListPairedDevicesRequest {}, credential))
        .await
        .unwrap();
    let mut plain = with_bearer(OpenStreamConnectionRequest {}, credential);
    plain.metadata_mut().insert(
        "origin",
        format!("http://{}", tailscale_host()).parse().unwrap(),
    );
    assert_eq!(
        phone
            .open_stream_connection(plain)
            .await
            .unwrap_err()
            .code(),
        tonic::Code::Unauthenticated
    );
    let mut open = with_bearer(OpenStreamConnectionRequest {}, credential);
    open.metadata_mut()
        .insert("origin", TAILSCALE_ORIGIN.parse().unwrap());
    let ticket = phone
        .open_stream_connection(open)
        .await
        .unwrap()
        .into_inner();
    let stream = url::Url::parse(&ticket.url).unwrap();
    assert_eq!(stream.host_str(), Some(tailscale_host()));
    assert!(
        stream
            .query_pairs()
            .any(|(key, value)| key == "ticket" && !value.is_empty())
    );
}

/// Tailscale Serve forwards to loopback with the HTTPS authority.
async fn tailnet_client(port: u16) -> ConnectionServiceClient<tonic::transport::Channel> {
    let channel = tonic::transport::Endpoint::from_shared(format!("http://127.0.0.1:{port}"))
        .unwrap()
        .origin(TAILSCALE_ORIGIN.parse().unwrap())
        .connect()
        .await
        .unwrap();
    ConnectionServiceClient::new(channel)
}

fn with_bearer<T>(message: T, credential: &str) -> tonic::Request<T> {
    let mut request = tonic::Request::new(message);
    request.metadata_mut().insert(
        "authorization",
        format!("Bearer {credential}").parse().unwrap(),
    );
    request
}

#[tokio::test]
async fn a_stored_lan_credential_without_an_origin_cannot_access_a_peer_or_get_a_ticket() {
    let installation = enabled_installation();
    let server = spawn(installation.path());
    // A joined box may receive the device from an older peer after startup.
    let data_home = installation.path().join(".run/dev-state/data");
    let pool = mimux_infra::db::build_runtime_pool(&mimux_infra::db::database_path_in(&data_home))
        .await
        .unwrap();
    let credential = mimux_infra::connections::generate_credential().unwrap();
    sqlx::query(
        "INSERT INTO paired_device (device_id, credential_hash, label, origin, created_at) \
         VALUES (lower(hex(randomblob(16))), ?, 'Old phone', 'http://192.0.2.25:7682', 1)",
    )
    .bind(mimux_infra::connections::credential_hash(&credential).as_slice())
    .execute(&pool)
    .await
    .unwrap();
    pool.close().await;

    let mut local = ConnectionServiceClient::new(support::connect(server.port()).await);
    let devices = local
        .list_paired_devices(ListPairedDevicesRequest {})
        .await
        .unwrap()
        .into_inner()
        .devices;
    assert_eq!(devices[0].origin, "http://192.0.2.25:7682");

    let mut phone = tailnet_client(server.port()).await;
    let bearer = credential.expose();
    assert_eq!(
        phone
            .list_paired_devices(with_bearer(ListPairedDevicesRequest {}, bearer))
            .await
            .unwrap_err()
            .code(),
        tonic::Code::Unauthenticated
    );
    assert_eq!(
        phone
            .open_stream_connection(with_bearer(OpenStreamConnectionRequest {}, bearer))
            .await
            .unwrap_err()
            .code(),
        tonic::Code::Unauthenticated
    );
}

#[tokio::test]
async fn tailscale_rpcs_report_conflicts_and_unusable_cli_output() {
    let installation = installation();
    let server = spawn(installation.path());
    let mut client = ConnectionServiceClient::new(support::connect(server.port()).await);
    let conflict = r#"{"schema_version":1,"state":"conflict","reason":"Existing mapping belongs to another service."}"#;
    std::fs::write(installation.path().join("state"), conflict).unwrap();
    assert_eq!(
        status(&mut client).await,
        tailscale_access::State::Conflict(
            "Existing mapping belongs to another service.".to_owned()
        )
    );
    assert_eq!(
        failure(
            &client
                .enable_tailscale_access(EnableTailscaleAccessRequest {})
                .await
                .unwrap_err()
        ),
        (
            tonic::Code::FailedPrecondition,
            ErrorReason::TailscaleConflict,
            None
        )
    );
    assert_eq!(
        std::fs::read_to_string(installation.path().join("state")).unwrap(),
        conflict
    );
    std::fs::write(
        installation.path().join("state"),
        r#"{"schema_version":1,"state":"unavailable","code":"not_connected","reason":"offline"}"#,
    )
    .unwrap();
    assert_eq!(
        failure(
            &client
                .enable_tailscale_access(EnableTailscaleAccessRequest {})
                .await
                .unwrap_err()
        ),
        (
            tonic::Code::FailedPrecondition,
            ErrorReason::TailscaleUnavailable,
            Some(TailscaleUnavailableReason::NotConnected)
        )
    );
    for report in [
        "invalid output",
        r#"{"schema_version":2,"state":"disabled"}"#,
        r#"{"schema_version":1,"state":"unavailable","reason":"not installed"}"#,
        r#"{"schema_version":1,"state":"unavailable","code":"future_reason","reason":"offline"}"#,
    ] {
        std::fs::write(installation.path().join("state"), report).unwrap();
        assert!(
            matches!(status(&mut client).await,
                tailscale_access::State::Unavailable(error)
                    if error.reason == i32::from(TailscaleUnavailableReason::CliIncompatible)
            ),
            "invalid report was accepted: {report}"
        );
    }
    std::fs::write(
        installation.path().join("state"),
        r#"{"schema_version":1,"state":"enabled","url":"https://fixture.test.ts.net"}"#,
    )
    .unwrap();
    std::fs::write(installation.path().join("status-exit"), "5").unwrap();
    assert!(matches!(status(&mut client).await,
        tailscale_access::State::Unavailable(error)
            if error.reason == i32::from(TailscaleUnavailableReason::CliIncompatible)
    ));
}

#[tokio::test]
async fn tailscale_command_failures_use_exit_categories_instead_of_diagnostic_text() {
    let installation = installation();
    let server = spawn(installation.path());
    let mut client = ConnectionServiceClient::new(support::connect(server.port()).await);
    for (exit_code, code, reason) in [
        (
            "2",
            tonic::Code::FailedPrecondition,
            TailscaleUnavailableReason::CommandFailed,
        ),
        (
            "4",
            tonic::Code::FailedPrecondition,
            TailscaleUnavailableReason::CliIncompatible,
        ),
        (
            "5",
            tonic::Code::FailedPrecondition,
            TailscaleUnavailableReason::CliIncompatible,
        ),
        (
            "1",
            tonic::Code::Internal,
            TailscaleUnavailableReason::CommandFailed,
        ),
    ] {
        std::fs::write(installation.path().join("mutation-exit"), exit_code).unwrap();
        let expected = (code, ErrorReason::TailscaleUnavailable, Some(reason));
        assert_eq!(
            failure(
                &client
                    .enable_tailscale_access(EnableTailscaleAccessRequest {})
                    .await
                    .unwrap_err()
            ),
            expected
        );
        assert_eq!(
            failure(
                &client
                    .disable_tailscale_access(DisableTailscaleAccessRequest {})
                    .await
                    .unwrap_err()
            ),
            expected
        );
    }
    std::fs::write(installation.path().join("status-exit"), "1").unwrap();
    assert!(matches!(status(&mut client).await,
        tailscale_access::State::Unavailable(error)
            if error.reason == i32::from(TailscaleUnavailableReason::CommandFailed)
    ));

    std::fs::remove_file(installation.path().join("mimux")).unwrap();
    assert!(matches!(status(&mut client).await,
        tailscale_access::State::Unavailable(error)
            if error.reason == i32::from(TailscaleUnavailableReason::CliIncompatible)
    ));
}

#[tokio::test]
async fn tailscale_status_preserves_reason_codes_and_diagnostics_through_the_rpc() {
    let installation = installation();
    let server = spawn(installation.path());
    let mut client = ConnectionServiceClient::new(support::connect(server.port()).await);
    for (code, expected) in [
        ("not_installed", TailscaleUnavailableReason::NotInstalled),
        ("not_connected", TailscaleUnavailableReason::NotConnected),
        ("node_missing", TailscaleUnavailableReason::NodeMissing),
        (
            "dns_unavailable",
            TailscaleUnavailableReason::DnsUnavailable,
        ),
        (
            "https_unavailable",
            TailscaleUnavailableReason::HttpsUnavailable,
        ),
        (
            "version_unsupported",
            TailscaleUnavailableReason::VersionUnsupported,
        ),
        ("command_failed", TailscaleUnavailableReason::CommandFailed),
        (
            "command_timed_out",
            TailscaleUnavailableReason::CommandTimedOut,
        ),
        (
            "cli_incompatible",
            TailscaleUnavailableReason::CliIncompatible,
        ),
    ] {
        let message = "Diagnóstico: not installed offline MagicDNS too old matching mimux";
        let report = serde_json::json!({
            "schema_version": 1, "state": "unavailable", "code": code, "reason": message
        });
        std::fs::write(
            installation.path().join("state"),
            serde_json::to_vec(&report).unwrap(),
        )
        .unwrap();
        let state = status(&mut client).await;
        assert_eq!(
            state,
            tailscale_access::State::Unavailable(TailscaleUnavailable {
                reason: i32::from(expected),
                message: message.to_owned(),
            })
        );
        let decoded = mimux_models::connections::TailscaleAccess::try_from(TailscaleAccess {
            state: Some(state),
        })
        .unwrap();
        assert!(
            matches!(decoded, mimux_models::connections::TailscaleAccess::Unavailable(error)
            if error.reason.code() == code && error.message == message)
        );
    }
}

const TAILSCALE_ORIGIN: &str = "https://fixture.test.ts.net";
// The server's pairing attempts module names its limits the same.
const PAIRING_ATTEMPTS_PER_CLIENT_MAX: u8 = 5;
const PAIRING_ATTEMPTS_MAX: u8 = 20;

#[tokio::test]
async fn the_loopback_listener_answers_loopback_names_and_the_enabled_tailscale_name_only() {
    let installation = enabled_installation();
    let server = spawn(installation.path());
    let port = server.port();
    assert_eq!(
        installation.status_reads(),
        0,
        "nothing has told the server its Tailscale name yet"
    );
    assert_eq!(
        manifest_status(port, tailscale_host()).await,
        reqwest::StatusCode::OK,
        "the first request Tailscale Serve forwards has the server read its Tailscale name"
    );
    assert_eq!(installation.status_reads(), 1);
    for host in [
        format!("127.0.0.1:{port}"),
        format!("localhost:{port}"),
        format!("[::1]:{port}"),
    ] {
        assert_eq!(
            manifest_status(port, &host).await,
            reqwest::StatusCode::OK,
            "{host}"
        );
    }
    let rebound = format!("rebound.example:{port}");
    assert_eq!(
        manifest_status(port, &rebound).await,
        reqwest::StatusCode::MISDIRECTED_REQUEST
    );
    let rebound_rpc = reqwest::Client::new()
        .post(format!(
            "http://127.0.0.1:{port}/mimux.v1.ConnectionService/GetConnectionAuthentication"
        ))
        .header(reqwest::header::HOST, &rebound)
        .header("content-type", "application/grpc-web+proto")
        .body(vec![0_u8; 5])
        .send()
        .await
        .unwrap();
    assert_eq!(
        rebound_rpc.status(),
        reqwest::StatusCode::MISDIRECTED_REQUEST
    );
    ConnectionServiceClient::new(support::connect(port).await)
        .disable_tailscale_access(DisableTailscaleAccessRequest {})
        .await
        .unwrap();
    assert_eq!(
        manifest_status(port, tailscale_host()).await,
        reqwest::StatusCode::MISDIRECTED_REQUEST,
        "a disabled mapping leaves no Tailscale name to answer"
    );
}

#[tokio::test]
async fn tailnet_devices_and_this_computer_spend_their_own_pairing_attempts_under_a_cap_for_all() {
    let installation = enabled_installation();
    let server = spawn(installation.path());
    let endpoint =
        tonic::transport::Endpoint::from_shared(format!("http://127.0.0.1:{}", server.port()))
            .unwrap();
    let mut tailnet = tailnet_client(server.port()).await;
    let localhost = format!("http://localhost:{}", server.port());
    let mut local = ConnectionServiceClient::new(
        endpoint
            .origin(localhost.parse().unwrap())
            .connect()
            .await
            .unwrap(),
    );
    for _ in 0..PAIRING_ATTEMPTS_PER_CLIENT_MAX {
        assert_eq!(
            guess_pairing_code(&mut tailnet, TAILSCALE_ORIGIN, Some("100.64.0.1")).await,
            tonic::Code::Unauthenticated
        );
    }
    assert_eq!(
        guess_pairing_code(&mut tailnet, TAILSCALE_ORIGIN, Some("100.64.0.1")).await,
        tonic::Code::ResourceExhausted
    );
    assert_eq!(
        guess_pairing_code(
            &mut tailnet,
            TAILSCALE_ORIGIN,
            Some("198.51.100.1, 100.64.0.1")
        )
        .await,
        tonic::Code::ResourceExhausted,
        "Tailscale Serve writes the last address, so one the device adds ahead of it changes nothing"
    );
    assert_eq!(
        guess_pairing_code(&mut tailnet, TAILSCALE_ORIGIN, Some("100.64.0.2")).await,
        tonic::Code::Unauthenticated,
        "another tailnet device keeps its own attempts"
    );
    // Tailscale Serve passes on the Host a tailnet device sends and adds X-Forwarded-For, so a
    // device can name localhost; such requests share one client's attempts, whatever address
    // they carry.
    for device in 0..PAIRING_ATTEMPTS_PER_CLIENT_MAX {
        assert_eq!(
            guess_pairing_code(&mut local, &localhost, Some(&format!("100.64.1.{device}"))).await,
            tonic::Code::Unauthenticated
        );
    }
    assert_eq!(
        guess_pairing_code(&mut local, &localhost, Some("100.64.1.99")).await,
        tonic::Code::ResourceExhausted
    );
    assert_eq!(
        guess_pairing_code(&mut local, &localhost, None).await,
        tonic::Code::Unauthenticated,
        "forwarded requests naming localhost leave this computer's attempts alone"
    );
    let attempts_taken = 2 * PAIRING_ATTEMPTS_PER_CLIENT_MAX + 2;
    for device in attempts_taken..PAIRING_ATTEMPTS_MAX {
        assert_eq!(
            guess_pairing_code(
                &mut tailnet,
                TAILSCALE_ORIGIN,
                Some(&format!("100.64.2.{device}"))
            )
            .await,
            tonic::Code::Unauthenticated
        );
    }
    assert_eq!(
        guess_pairing_code(&mut tailnet, TAILSCALE_ORIGIN, Some("100.64.3.1")).await,
        tonic::Code::ResourceExhausted,
        "every client together stops at the cap"
    );
    assert_eq!(
        guess_pairing_code(&mut local, &localhost, None).await,
        tonic::Code::ResourceExhausted,
        "the cap holds this computer too"
    );
}

/// The status of the client's manifest on the loopback listener for a request naming `host`.
async fn manifest_status(port: u16, host: &str) -> reqwest::StatusCode {
    reqwest::Client::new()
        .get(format!("http://127.0.0.1:{port}/manifest.webmanifest"))
        .header(reqwest::header::HOST, host)
        .send()
        .await
        .unwrap()
        .status()
}

/// Guesses a pairing code from `page`, with `X-Forwarded-For` naming `forwarded_for` as
/// Tailscale Serve names the device whose request it forwards, or without it as this computer's
/// programs send.
async fn guess_pairing_code(
    client: &mut ConnectionServiceClient<tonic::transport::Channel>,
    page: &str,
    forwarded_for: Option<&str>,
) -> tonic::Code {
    let mut request = tonic::Request::new(PairDeviceRequest {
        credential: "000000".to_owned(),
        label: "Guess".to_owned(),
        credential_in_response: false,
    });
    request
        .metadata_mut()
        .insert("origin", page.parse().unwrap());
    if let Some(forwarded_for) = forwarded_for {
        request
            .metadata_mut()
            .insert("x-forwarded-for", forwarded_for.parse().unwrap());
    }
    client.pair_device(request).await.unwrap_err().code()
}

/// Linux routes all of 127.0.0.0/8 to loopback, so this stands in for this machine's Tailscale
/// address.
#[cfg(target_os = "linux")]
const TAILSCALE_ADDRESS_STAND_IN: std::net::Ipv4Addr = std::net::Ipv4Addr::new(127, 0, 0, 2);

#[cfg(target_os = "linux")]
#[tokio::test]
async fn the_stream_port_opens_at_the_tailscale_addresses_only_while_serve_maps_the_server() {
    let installation = installation();
    let server = spawn(installation.path());
    let bootstrap = support::stream_bootstrap(server.port()).await;
    let port = url::Url::parse(&bootstrap.url).unwrap().port().unwrap();
    let mut client = ConnectionServiceClient::new(support::connect(server.port()).await);
    assert!(
        udp_port_held(std::net::Ipv4Addr::LOCALHOST, port),
        "the stream listener binds loopback"
    );
    assert!(
        !udp_port_held(TAILSCALE_ADDRESS_STAND_IN, port),
        "nothing else without an access route"
    );

    installation.report(&format!(
        r#"{{"schema_version":1,"state":"enabled","url":"{TAILSCALE_ORIGIN}","addresses":["{TAILSCALE_ADDRESS_STAND_IN}"]}}"#
    ));
    assert_eq!(
        status(&mut client).await,
        tailscale_access::State::HttpsOrigin(TAILSCALE_ORIGIN.to_owned())
    );
    assert!(udp_port_held(TAILSCALE_ADDRESS_STAND_IN, port));

    installation.report(r#"{"schema_version":1,"state":"disabled"}"#);
    assert_eq!(
        status(&mut client).await,
        tailscale_access::State::Available(true)
    );
    let released_by = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while udp_port_held(TAILSCALE_ADDRESS_STAND_IN, port) {
        assert!(
            std::time::Instant::now() < released_by,
            "the stream listener leaves the Tailscale address once Serve no longer maps the server"
        );
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert!(udp_port_held(std::net::Ipv4Addr::LOCALHOST, port));
}

/// Whether some socket holds UDP `port` at `address`, as a stream listener bound there does.
#[cfg(target_os = "linux")]
fn udp_port_held(address: std::net::Ipv4Addr, port: u16) -> bool {
    matches!(
        std::net::UdpSocket::bind((address, port)),
        Err(error) if error.kind() == std::io::ErrorKind::AddrInUse
    )
}

/// Reads the typed classification a client presents, never the status message.
fn failure(
    status: &tonic::Status,
) -> (tonic::Code, ErrorReason, Option<TailscaleUnavailableReason>) {
    let detail = ErrorDetail::decode(status.details()).unwrap();
    (
        status.code(),
        detail.reason(),
        detail
            .tailscale_unavailable_reason
            .map(|_| detail.tailscale_unavailable_reason()),
    )
}

async fn status(client: &mut ConnectionServiceClient<support::Channel>) -> tailscale_access::State {
    client
        .get_tailscale_access(GetTailscaleAccessRequest {})
        .await
        .unwrap()
        .into_inner()
        .access
        .unwrap()
        .state
        .unwrap()
}

fn installation() -> TailscaleInstallation {
    with_migrated_data_home(TailscaleInstallation::disabled())
}

/// An installation whose Tailscale access is on at [`TAILSCALE_ORIGIN`].
fn enabled_installation() -> TailscaleInstallation {
    with_migrated_data_home(TailscaleInstallation::enabled_at(TAILSCALE_ORIGIN))
}

fn with_migrated_data_home(installation: TailscaleInstallation) -> TailscaleInstallation {
    support::migrate_data_home(&installation.path().join(".run/dev-state/data"));
    installation
}

fn tailscale_host() -> &'static str {
    TAILSCALE_ORIGIN.strip_prefix("https://").unwrap()
}

fn spawn(directory: &Path) -> support::ServerProcess {
    support::spawn_on_free_port(|port| {
        support::isolated_command(&directory.join("mimux-server"), directory, &[])
            .args(["--hermetic", "--port", &port.to_string()])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap()
    })
}
