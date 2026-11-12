#![cfg(test)]

use std::process::Stdio;

use mimux_models::connections::PairingState;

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
    assert_eq!(authentication.wire_contract, mimux_wire::WIRE_CONTRACT);
    assert_eq!(
        authentication.upload_size_bytes_max,
        Some(mimux_models::UploadFileBytes::SIZE_BYTES_MAX_U64),
        "launches read the upload limit from the authentication check"
    );
}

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
    let mut issue = tonic::Request::new(IssuePairingCredentialRequest {
        origin: origin.clone(),
    });
    issue.metadata_mut().insert(
        "authorization",
        format!("Bearer {}", host.expose()).parse().unwrap(),
    );
    let grant = client
        .issue_pairing_credential(issue)
        .await
        .unwrap()
        .into_inner();
    let credential = grant.credential;
    assert_eq!(credential.len(), 6);
    assert!(credential.bytes().all(|byte| byte.is_ascii_digit()));
    let exchange = || {
        let mut request = tonic::Request::new(PairDeviceRequest {
            credential: credential.clone(),
            label: "Test phone".to_owned(),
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

#[tokio::test]
async fn a_page_from_another_origin_pairs_and_keeps_its_own_credential() {
    use mimux_wire::pb::*;
    let workspace = tempfile::tempdir().unwrap();
    let data_home = workspace.path().join(".run/dev-state/data");
    support::migrate_data_home(&data_home);
    let server = spawn_hermetic(workspace.path());
    let server_origin = format!("http://127.0.0.1:{}", server.port());
    // Another port on the same host is the same site, like two computers in one tailnet.
    let page_origin = &format!("http://127.0.0.1:{}", server.port().wrapping_add(1));
    let host = mimux_infra::connections::read_host_credential(&data_home.join("mimux")).unwrap();
    assert!(preflight_allows(&server_origin, page_origin).await);
    assert!(!preflight_allows(&server_origin, "http://attacker.invalid").await);
    // The service worker matches cached assets by `Vary`, so assets must not vary by origin.
    let asset = reqwest::Client::new()
        .get(format!("{server_origin}/"))
        .header("origin", page_origin)
        .send()
        .await
        .unwrap();
    assert!(
        asset
            .headers()
            .get_all("vary")
            .iter()
            .all(|value| !value.to_str().unwrap().contains("origin"))
    );
    let mut client = anonymous_client(server.port()).await;
    let grant = client
        .issue_pairing_credential(host_request(
            IssuePairingCredentialRequest {
                origin: server_origin.clone(),
            },
            &host,
        ))
        .await
        .unwrap()
        .into_inner();
    let mut pair = tonic::Request::new(PairDeviceRequest {
        credential: grant.credential,
        label: "Test phone".to_owned(),
    });
    pair.metadata_mut()
        .insert("origin", page_origin.parse().unwrap());
    let cookie = client
        .pair_device(pair)
        .await
        .unwrap()
        .metadata()
        .get("set-cookie")
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let from = |origin: &str| {
        let mut request = tonic::Request::new(ListPairedDevicesRequest {});
        request
            .metadata_mut()
            .insert("cookie", cookie.parse().unwrap());
        request
            .metadata_mut()
            .insert("origin", origin.parse().unwrap());
        request
    };
    let devices = client.list_paired_devices(from(page_origin)).await.unwrap();
    assert_eq!(
        devices
            .metadata()
            .get("access-control-allow-origin")
            .unwrap(),
        page_origin.as_str()
    );
    assert_eq!(&devices.into_inner().devices[0].origin, page_origin);
    assert_eq!(
        client
            .list_paired_devices(from(&server_origin))
            .await
            .unwrap_err()
            .code(),
        tonic::Code::Unauthenticated
    );
    let mut open = tonic::Request::new(OpenStreamConnectionRequest {});
    open.metadata_mut()
        .insert("cookie", cookie.parse().unwrap());
    open.metadata_mut()
        .insert("origin", page_origin.parse().unwrap());
    let bootstrap = client
        .open_stream_connection(open)
        .await
        .unwrap()
        .into_inner();
    assert_eq!(
        url::Url::parse(&bootstrap.url).unwrap().host_str(),
        Some("127.0.0.1")
    );
    support::streaming::StreamConnection::connect(bootstrap, page_origin)
        .await
        .unwrap();
}

/// Reports whether a browser on `origin` may read credentialed responses from the server.
async fn preflight_allows(server_origin: &str, origin: &str) -> bool {
    let response = reqwest::Client::new()
        .request(
            reqwest::Method::OPTIONS,
            format!("{server_origin}/mimux.v1.ConnectionService/PairDevice"),
        )
        .header("origin", origin)
        .header("access-control-request-method", "POST")
        .header("access-control-request-headers", "content-type,x-grpc-web")
        .send()
        .await
        .unwrap();
    let headers = response.headers();
    response.status().is_success()
        && headers
            .get("access-control-allow-origin")
            .is_some_and(|value| value == origin)
        && headers
            .get("access-control-allow-credentials")
            .is_some_and(|value| value == "true")
}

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
    for _ in 0..100 {
        let found = std::fs::read_to_string(&log)
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
            .map(|event| event["fields"].clone())
            .find(|fields| fields["message"] == "client page started");
        if found.is_some() {
            return found;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    None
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
async fn pairing_watch_reports_expiry_and_releases_its_slot() {
    use mimux_wire::pb::*;
    let workspace = tempfile::tempdir().unwrap();
    let data_home = workspace.path().join(".run/dev-state/data");
    support::migrate_data_home(&data_home);
    let server = spawn_hermetic(workspace.path());
    let host = mimux_infra::connections::read_host_credential(&data_home.join("mimux")).unwrap();
    let authorization = format!("Bearer {}", host.expose())
        .parse::<tonic::metadata::MetadataValue<_>>()
        .unwrap();
    let mut client = anonymous_client(server.port()).await;
    let mut issue = tonic::Request::new(IssuePairingCredentialRequest {
        origin: format!("http://127.0.0.1:{}", server.port()),
    });
    issue
        .metadata_mut()
        .insert("authorization", authorization.clone());
    let grant = client
        .issue_pairing_credential(issue)
        .await
        .unwrap()
        .into_inner();
    let code = grant.credential;
    let database = sqlx::SqlitePool::connect(&format!(
        "sqlite://{}",
        data_home.join("mimux/mimux.db").display()
    ))
    .await
    .unwrap();
    sqlx::query("UPDATE pairing_grant SET expires_at = unixepoch() + 1")
        .execute(&database)
        .await
        .unwrap();
    let mut bootstrap_request = tonic::Request::new(OpenStreamConnectionRequest {});
    bootstrap_request
        .metadata_mut()
        .insert("authorization", authorization.clone());
    let bootstrap = client
        .open_stream_connection(bootstrap_request)
        .await
        .unwrap()
        .into_inner();
    let transport = support::streaming::StreamConnection::connect(
        bootstrap,
        &format!("http://127.0.0.1:{}", server.port()),
    )
    .await
    .unwrap();
    let watch = || {
        stream_open::Request::Pairing(WatchPairingRequest {
            credential: code.clone(),
        })
    };
    let mut updates = support::streaming::Updates::<WatchPairingResponse>::new(
        transport.open(watch()).await.unwrap(),
    );
    let first = updates.message().await.unwrap().unwrap();
    let expired = match pairing_state(first.status.clone()) {
        PairingState::Pending { .. } => {
            tokio::time::timeout(std::time::Duration::from_secs(3), updates.message())
                .await
                .unwrap()
                .unwrap()
                .unwrap()
        }
        _ => first,
    };
    assert_eq!(pairing_state(expired.status), PairingState::Expired);
    assert!(updates.message().await.unwrap().is_none());
    for _ in 0..12 {
        let mut updates = support::streaming::Updates::<WatchPairingResponse>::new(
            transport.open(watch()).await.unwrap(),
        );
        assert_eq!(
            pairing_state(updates.message().await.unwrap().unwrap().status),
            PairingState::Expired
        );
        assert!(updates.message().await.unwrap().is_none());
    }
    database.close().await;
}

#[tokio::test]
async fn pairing_watch_reports_completion_and_recovers_after_restart() {
    use mimux_wire::pb::*;
    let workspace = tempfile::tempdir().unwrap();
    let data_home = workspace.path().join(".run/dev-state/data");
    support::migrate_data_home(&data_home);
    let server = spawn_hermetic(workspace.path());
    let origin = format!("http://127.0.0.1:{}", server.port());
    let host = mimux_infra::connections::read_host_credential(&data_home.join("mimux")).unwrap();
    let mut client = anonymous_client(server.port()).await;
    let grant = client
        .issue_pairing_credential(host_request(
            IssuePairingCredentialRequest {
                origin: origin.clone(),
            },
            &host,
        ))
        .await
        .unwrap()
        .into_inner();
    let credential = grant.credential;
    let now = i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs(),
    )
    .unwrap();
    assert!((895..=900).contains(&(grant.expires_at_unix_seconds - now)));
    let status_request = || {
        host_request(
            GetPairingStatusRequest {
                credential: credential.clone(),
            },
            &host,
        )
    };
    assert_eq!(
        pairing_state(
            client
                .get_pairing_status(status_request())
                .await
                .unwrap()
                .into_inner()
                .status
        ),
        PairingState::Pending {
            expires_at_unix_seconds: grant.expires_at_unix_seconds
        }
    );
    let mut updates = watch_pairing(server.port(), &credential, &host).await;
    assert!(matches!(
        pairing_state(updates.message().await.unwrap().unwrap().status),
        PairingState::Pending { .. }
    ));
    let mut exchange = tonic::Request::new(PairDeviceRequest {
        credential: credential.clone(),
        label: "Stream phone".to_owned(),
    });
    exchange
        .metadata_mut()
        .insert("origin", origin.parse().unwrap());
    let paired = client.pair_device(exchange).await.unwrap().into_inner();
    let expected = PairingState::Paired {
        device_id: mimux_models::connections::PairedDeviceId::parse(paired.device_id).unwrap(),
        label: mimux_models::connections::ConnectionLabel::parse("Stream phone".to_owned())
            .unwrap(),
    };
    let status = client
        .get_pairing_status(status_request())
        .await
        .unwrap()
        .into_inner();
    assert_eq!(pairing_state(status.status.clone()), expected);
    let completion = tokio::time::timeout(std::time::Duration::from_secs(2), updates.message())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(pairing_state(completion.status.clone()), expected);
    assert!(updates.message().await.unwrap().is_none());
    let server = restart_hermetic(server, workspace.path());
    let mut client = anonymous_client(server.port()).await;
    assert_eq!(
        client
            .get_pairing_status(status_request())
            .await
            .unwrap()
            .into_inner(),
        status
    );
    let mut restored = watch_pairing(server.port(), &credential, &host).await;
    assert_eq!(
        restored.message().await.unwrap().unwrap().status,
        completion.status
    );
    assert!(restored.message().await.unwrap().is_none());
}

async fn watch_pairing(
    port: u16,
    credential: &str,
    host: &mimux_models::connections::ConnectionCredential,
) -> support::streaming::Updates<mimux_wire::pb::WatchPairingResponse> {
    use mimux_wire::pb::*;
    let bootstrap = anonymous_client(port)
        .await
        .open_stream_connection(host_request(OpenStreamConnectionRequest {}, host))
        .await
        .unwrap()
        .into_inner();
    let transport = support::streaming::StreamConnection::connect(
        bootstrap,
        &format!("http://127.0.0.1:{port}"),
    )
    .await
    .unwrap();
    support::streaming::Updates::new(
        transport
            .open(stream_open::Request::Pairing(WatchPairingRequest {
                credential: credential.to_owned(),
            }))
            .await
            .unwrap(),
    )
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
        .issue_pairing_credential(IssuePairingCredentialRequest { origin })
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
                target: mimux_wire::terminal::TerminalTarget::Named(
                    mimux_models::HostSession::local(
                        mimux_models::SessionName::try_new(mimux_server::ECHO_TERM.to_owned())
                            .unwrap(),
                    ),
                ),
                dimensions: mimux_wire::terminal::TerminalDimensions::default(),
                visibility: mimux_wire::terminal::TerminalVisibility::Shown,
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
