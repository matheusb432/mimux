//! Pairing codes and grants: single use, revocation, expiry, guess limits per client, persisted
//! phone codes, and replaced codes.

use std::process::Stdio;

use mimux_models::connections::PairingState;

use super::{anonymous_client, host_request, pairing_state, restart_hermetic, spawn_hermetic};
use crate::support;

#[tokio::test]
async fn pairing_is_single_use_and_revocation_removes_access() {
    use mimux_wire::pb::*;
    let workspace = tempfile::tempdir().unwrap();
    let data_home = workspace.path().join(".run/dev-state/data");
    support::migrate_data_home(&data_home);
    let server = spawn_hermetic(workspace.path());
    let origin = format!("http://127.0.0.1:{}", server.port());
    let host = mimux_infra::connections::read_host_credential(&data_home.join("mimux")).unwrap();
    let mut client = anonymous_client(server.port()).await;
    let credential = client
        .issue_pairing_credential(host_request(
            IssuePairingCredentialRequest {
                origin: origin.clone(),
                passcode: None,
            },
            &host,
        ))
        .await
        .unwrap()
        .into_inner()
        .credential;
    assert_eq!(credential.len(), 6);
    assert!(credential.bytes().all(|byte| byte.is_ascii_digit()));
    let exchange = || {
        let mut request = tonic::Request::new(PairDeviceRequest {
            credential: credential.clone(),
            label: "Test phone".to_owned(),
            credential_in_response: false,
        });
        request
            .metadata_mut()
            .insert("origin", origin.parse().unwrap());
        request
    };
    let paired = client.pair_device(exchange()).await.unwrap();
    let cookie = paired
        .metadata()
        .get("set-cookie")
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let device_id = paired.into_inner().device_id;
    let replay = client.pair_device(exchange()).await.unwrap_err();
    assert_eq!(replay.code(), tonic::Code::Unauthenticated);
    assert_eq!(
        <ErrorDetail as prost::Message>::decode(replay.details())
            .unwrap()
            .reason(),
        ErrorReason::PairingInvalid
    );
    let authorized = || {
        let mut request = tonic::Request::new(ListPairedDevicesRequest {});
        request
            .metadata_mut()
            .insert("cookie", cookie.parse().unwrap());
        request
            .metadata_mut()
            .insert("origin", origin.parse().unwrap());
        request
    };
    assert_eq!(
        client
            .list_paired_devices(authorized())
            .await
            .unwrap()
            .into_inner()
            .devices[0]
            .device_id,
        device_id
    );
    let server = restart_hermetic(server, workspace.path());
    let mut client = anonymous_client(server.port()).await;
    assert_eq!(
        client
            .list_paired_devices(authorized())
            .await
            .unwrap()
            .into_inner()
            .devices[0]
            .device_id,
        device_id
    );
    let mut revoke = tonic::Request::new(RevokePairedDeviceRequest { device_id });
    revoke.metadata_mut().insert(
        "authorization",
        format!("Bearer {}", host.expose()).parse().unwrap(),
    );
    client.revoke_paired_device(revoke).await.unwrap();
    assert_eq!(
        client
            .list_paired_devices(authorized())
            .await
            .unwrap_err()
            .code(),
        tonic::Code::Unauthenticated
    );
}

// The echo terminal needs a raw-mode PTY, which Windows lacks.
#[cfg(unix)]
#[tokio::test]
async fn concurrent_pairing_consumes_one_grant_and_closes_revoked_sockets() {
    use futures_util::StreamExt as _;
    use mimux_wire::pb::{connection_service_client::ConnectionServiceClient, *};
    let workspace = tempfile::tempdir().unwrap();
    let data_home = workspace.path().join(".run/dev-state/data");
    support::migrate_data_home(&data_home);
    let server = spawn_hermetic(workspace.path());
    let origin = format!("http://127.0.0.1:{}", server.port());
    let mut host = ConnectionServiceClient::new(support::connect(server.port()).await);
    let grant = host
        .issue_pairing_credential(IssuePairingCredentialRequest {
            origin: origin.clone(),
            passcode: None,
        })
        .await
        .unwrap()
        .into_inner();
    let credential = grant.credential;
    let channel = tonic::transport::Endpoint::from_shared(origin.clone())
        .unwrap()
        .connect()
        .await
        .unwrap();
    let mut first = ConnectionServiceClient::new(channel.clone());
    let mut second = ConnectionServiceClient::new(channel);
    let exchange = |origin: &str, label: &str| {
        let mut request = tonic::Request::new(PairDeviceRequest {
            credential: credential.clone(),
            label: label.to_owned(),
            credential_in_response: false,
        });
        request
            .metadata_mut()
            .insert("origin", origin.parse().unwrap());
        request
    };
    assert_eq!(
        first
            .pair_device(exchange("http://attacker.invalid", "Phone"))
            .await
            .unwrap_err()
            .code(),
        tonic::Code::PermissionDenied
    );
    assert_eq!(
        first
            .pair_device(exchange(&origin, ""))
            .await
            .unwrap_err()
            .code(),
        tonic::Code::InvalidArgument
    );
    let (first, second) = tokio::join!(
        first.pair_device(exchange(&origin, "One")),
        second.pair_device(exchange(&origin, "Two"))
    );
    assert_ne!(first.is_ok(), second.is_ok());
    let (paired, denied) = match first {
        Ok(paired) => (paired, second.unwrap_err()),
        Err(denied) => (second.unwrap(), denied),
    };
    assert_eq!(denied.code(), tonic::Code::Unauthenticated);
    let cookie = paired
        .metadata()
        .get("set-cookie")
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap();
    let mut socket = paired_terminal_stream(server.port(), &origin, cookie).await;
    host.revoke_paired_device(RevokePairedDeviceRequest {
        device_id: paired.into_inner().device_id,
    })
    .await
    .unwrap();
    let closed = tokio::time::timeout(std::time::Duration::from_secs(2), socket.next())
        .await
        .unwrap();
    assert!(!matches!(closed, Some(Ok(_))));
    assert_eq!(
        reqwest::get(format!("{origin}/manifest.webmanifest"))
            .await
            .unwrap()
            .status(),
        reqwest::StatusCode::OK
    );
}

#[tokio::test]
async fn expired_pairing_does_not_authorize_a_browser() {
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
    let origin = format!("http://127.0.0.1:{}", server.port());
    let mut client = ConnectionServiceClient::new(support::connect(server.port()).await);
    let grant = client
        .issue_pairing_credential(IssuePairingCredentialRequest {
            origin: origin.clone(),
            passcode: None,
        })
        .await
        .unwrap()
        .into_inner();
    let pool = mimux_infra::db::build_runtime_pool(&mimux_infra::db::database_path_in(&data_home))
        .await
        .unwrap();
    sqlx::query("UPDATE pairing_grant SET expires_at = 0")
        .execute(&pool)
        .await
        .unwrap();
    let mut exchange = tonic::Request::new(PairDeviceRequest {
        credential: grant.credential,
        label: "Expired".to_owned(),
        credential_in_response: false,
    });
    exchange
        .metadata_mut()
        .insert("origin", origin.parse().unwrap());
    assert_eq!(
        client.pair_device(exchange).await.unwrap_err().code(),
        tonic::Code::Unauthenticated
    );
    assert_eq!(
        client
            .list_paired_devices(ListPairedDevicesRequest {})
            .await
            .unwrap()
            .into_inner()
            .devices,
        Vec::<mimux_wire::pb::PairedDevice>::new()
    );
}

#[tokio::test]
async fn short_pairing_codes_limit_online_guesses() {
    use mimux_wire::pb::PairDeviceRequest;
    let workspace = tempfile::tempdir().unwrap();
    support::migrate_data_home(&workspace.path().join(".run/dev-state/data"));
    let server = spawn_hermetic(workspace.path());
    let origin = format!("http://127.0.0.1:{}", server.port());
    let mut client = anonymous_client(server.port()).await;
    for attempt in 0..6 {
        let mut request = tonic::Request::new(PairDeviceRequest {
            credential: "000000".to_owned(),
            label: "Guess".to_owned(),
            credential_in_response: false,
        });
        request
            .metadata_mut()
            .insert("origin", origin.parse().unwrap());
        let expected = if attempt < 5 {
            tonic::Code::Unauthenticated
        } else {
            tonic::Code::ResourceExhausted
        };
        assert_eq!(
            client.pair_device(request).await.unwrap_err().code(),
            expected
        );
    }
}

// The network lab runs only on Linux.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread")]
async fn each_lan_device_spends_its_own_pairing_attempts() {
    use super::{enable_lan_access_at, run_on};
    let Some(mut lab) = support::network_lab::NetworkLab::enter(
        "connection_access::pairing::each_lan_device_spends_its_own_pairing_attempts",
    ) else {
        return;
    };
    let phone = lab.add_box("phone");
    let tablet = lab.add_box("tablet");
    let workspace = tempfile::tempdir().unwrap();
    support::migrate_data_home(&workspace.path().join(".run/dev-state/data"));
    let server = spawn_hermetic(workspace.path());
    let lan_port = enable_lan_access_at(server.port(), phone.hub_address()).await;
    let lan = format!("http://{}:{lan_port}", phone.hub_address());
    let phone_guesses = run_on(&phone, async {
        let mut codes = Vec::new();
        for _ in 0..6 {
            codes.push(guess_lan_pairing_code(&lan).await);
        }
        codes
    });
    let mut expected = vec![tonic::Code::Unauthenticated; 5];
    expected.push(tonic::Code::ResourceExhausted);
    assert_eq!(phone_guesses, expected);
    assert_eq!(
        run_on(&tablet, guess_lan_pairing_code(&lan)),
        tonic::Code::Unauthenticated,
        "another LAN device keeps its own attempts"
    );
}

/// Guesses a pairing code from a page at `lan`, the LAN listener's origin, as a device on the LAN
/// does.
#[cfg(target_os = "linux")]
async fn guess_lan_pairing_code(lan: &str) -> tonic::Code {
    use mimux_wire::pb::{PairDeviceRequest, connection_service_client::ConnectionServiceClient};
    let mut client = ConnectionServiceClient::new(
        tonic::transport::Endpoint::from_shared(lan.to_owned())
            .unwrap()
            .connect()
            .await
            .unwrap(),
    );
    client
        .pair_device(super::from_page(
            PairDeviceRequest {
                credential: "000000".to_owned(),
                label: "Guess".to_owned(),
                credential_in_response: false,
            },
            lan,
        ))
        .await
        .unwrap_err()
        .code()
}

#[tokio::test]
async fn connect_prints_a_persisted_phone_code_and_shares_it_with_connections() {
    use mimux_wire::pb::*;
    let workspace = tempfile::tempdir().unwrap();
    let data_home = workspace.path().join(".run/dev-state/data");
    support::migrate_data_home(&data_home);
    let server = spawn_hermetic(workspace.path());
    let host = mimux_infra::connections::read_host_credential(&data_home.join("mimux")).unwrap();
    let mut client = anonymous_client(server.port()).await;
    let mut enable = tonic::Request::new(EnableLanAccessRequest { port: None });
    enable.metadata_mut().insert(
        "authorization",
        format!("Bearer {}", host.expose()).parse().unwrap(),
    );
    client.enable_lan_access(enable).await.unwrap();
    let output = support::server_command(workspace.path(), &[])
        .args([
            "connections",
            "--port",
            &server.port().to_string(),
            "--data-directory",
        ])
        .arg(data_home.join("mimux"))
        .args(["open", "--no-open"])
        .env("NO_COLOR", "1")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let output = String::from_utf8(output.stdout).unwrap();
    assert!(!output.contains('\u{1b}'));
    assert!(output.contains("Expires in 15 minutes"));
    let url = output
        .lines()
        .find(|line| line.starts_with("http") && line.contains("/#pair="))
        .unwrap();
    let (origin, code) = mimux_models::connections::parse_pairing_url(url).unwrap();
    let (origin, code) = (origin.as_str(), code.expose());
    assert_eq!(code.len(), 6);
    assert!(output.contains(&format!("Code  {code}")));
    let management = output
        .lines()
        .find(|line| line.contains("#setup="))
        .unwrap();
    let fragment = url::Url::parse(management)
        .unwrap()
        .fragment()
        .unwrap()
        .to_owned();
    let parameters = url::form_urlencoded::parse(fragment.as_bytes())
        .collect::<std::collections::HashMap<_, _>>();
    assert_eq!(parameters.get("grant_url").unwrap(), url);
    let server = restart_hermetic(server, workspace.path());
    let channel = tonic::transport::Endpoint::from_shared(origin.to_owned())
        .unwrap()
        .connect()
        .await
        .unwrap();
    let mut phone = connection_service_client::ConnectionServiceClient::new(channel);
    let mut exchange = tonic::Request::new(PairDeviceRequest {
        credential: code.to_owned(),
        label: "CLI phone".to_owned(),
        credential_in_response: false,
    });
    exchange
        .metadata_mut()
        .insert("origin", origin.parse().unwrap());
    assert!(
        phone
            .pair_device(exchange)
            .await
            .unwrap()
            .metadata()
            .get("set-cookie")
            .is_some()
    );
    drop(server);
}

#[tokio::test]
async fn pairing_status_distinguishes_replaced_and_expired_codes() {
    use mimux_wire::pb::*;
    let workspace = tempfile::tempdir().unwrap();
    let data_home = workspace.path().join(".run/dev-state/data");
    support::migrate_data_home(&data_home);
    let server = spawn_hermetic(workspace.path());
    let origin = format!("http://127.0.0.1:{}", server.port());
    let mut client = connection_service_client::ConnectionServiceClient::new(
        support::connect(server.port()).await,
    );
    client
        .issue_pairing_credential(IssuePairingCredentialRequest {
            origin: origin.clone(),
            passcode: None,
        })
        .await
        .unwrap();
    let database = sqlx::SqlitePool::connect(&format!(
        "sqlite://{}",
        data_home.join("mimux/mimux.db").display()
    ))
    .await
    .unwrap();
    // A supported legacy credential cannot collide with the generated six-digit replacement.
    let old = mimux_models::connections::PairingCredential::parse("a".repeat(64)).unwrap();
    sqlx::query("UPDATE pairing_grant SET credential_hash = ?")
        .bind(mimux_infra::connections::pairing_credential_hash(&old).as_slice())
        .execute(&database)
        .await
        .unwrap();
    let replacement = client
        .issue_pairing_credential(IssuePairingCredentialRequest {
            origin,
            passcode: None,
        })
        .await
        .unwrap()
        .into_inner();
    let current = replacement.credential;
    assert_eq!(
        pairing_state(
            client
                .get_pairing_status(GetPairingStatusRequest {
                    credential: old.expose().to_owned()
                })
                .await
                .unwrap()
                .into_inner()
                .status
        ),
        PairingState::Unavailable
    );
    assert_eq!(
        client
            .get_pairing_status(GetPairingStatusRequest {
                credential: "invalid".to_owned()
            })
            .await
            .unwrap_err()
            .code(),
        tonic::Code::InvalidArgument
    );
    sqlx::query("UPDATE pairing_grant SET expires_at = 0")
        .execute(&database)
        .await
        .unwrap();
    assert_eq!(
        pairing_state(
            client
                .get_pairing_status(GetPairingStatusRequest {
                    credential: current
                })
                .await
                .unwrap()
                .into_inner()
                .status
        ),
        PairingState::Expired
    );
    database.close().await;
}

#[cfg(unix)]
async fn paired_terminal_stream(
    port: u16,
    origin: &str,
    cookie: &str,
) -> support::streaming::ClientStream {
    use futures_util::StreamExt as _;
    let mut request = tonic::Request::new(mimux_wire::pb::OpenStreamConnectionRequest {});
    request
        .metadata_mut()
        .insert("origin", origin.parse().unwrap());
    request
        .metadata_mut()
        .insert("cookie", cookie.parse().unwrap());
    let bootstrap = anonymous_client(port)
        .await
        .open_stream_connection(request)
        .await
        .unwrap()
        .into_inner();
    let mut stream = support::streaming::StreamConnection::connect(bootstrap, origin)
        .await
        .unwrap()
        .open(mimux_wire::pb::stream_open::Request::Terminal(
            mimux_wire::terminal::encode_terminal_hello(&mimux_wire::terminal::TerminalHello {
                held_recent_files: None,
                target: mimux_wire::terminal::TerminalTarget::Named(
                    mimux_models::HostSession::local(
                        mimux_models::SessionName::try_new(mimux_server::ECHO_TERM.to_owned())
                            .unwrap(),
                    ),
                ),
                dimensions: mimux_wire::terminal::TerminalDimensions::default(),
                visibility: mimux_wire::terminal::TerminalVisibility::Shown,
                output_cadence: None,
            }),
        ))
        .await
        .unwrap();
    assert!(matches!(
        mimux_wire::terminal::decode_terminal_server_frame(stream.next().await.unwrap().unwrap())
            .unwrap(),
        mimux_wire::terminal::TerminalServerFrame::Hello { .. }
    ));
    stream
}
