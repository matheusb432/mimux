#![cfg(test)]

use std::process::{Command, Stdio};

mod support;

#[tokio::test]
async fn unpaired_clients_cannot_open_terminal_connections() {
    let workspace = tempfile::tempdir().unwrap();
    support::migrate_data_home(&workspace.path().join(".run/dev-state/data"));
    let server = support::spawn_on_free_port(|port| {
        Command::new(env!("CARGO_BIN_EXE_mimux-server"))
            .args(["--hermetic", "--port", &port.to_string()])
            .current_dir(workspace.path())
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
    let credential = grant.url.split_once("#pair=").unwrap().1.to_owned();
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
    assert_eq!(
        client.pair_device(exchange()).await.unwrap_err().code(),
        tonic::Code::Unauthenticated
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
        Command::new(env!("CARGO_BIN_EXE_mimux-server"))
            .args(["--hermetic", "--port", &port.to_string()])
            .current_dir(workspace.path())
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
        Command::new(env!("CARGO_BIN_EXE_mimux-server"))
            .args(["--hermetic", "--port", &port.to_string()])
            .current_dir(workspace.path())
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
    let credential = grant.url.split_once("#pair=").unwrap().1.to_owned();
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
    assert!(!matches!(
        closed,
        Some(Ok(mimux_wire::streaming::StreamMessage::Binary(_)))
    ));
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
        Command::new(env!("CARGO_BIN_EXE_mimux-server"))
            .args(["--hermetic", "--port", &port.to_string()])
            .current_dir(workspace.path())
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
        credential: grant.url.split_once("#pair=").unwrap().1.to_owned(),
        label: "Expired".to_owned(),
    });
    exchange
        .metadata_mut()
        .insert("origin", origin.parse().unwrap());
    assert_eq!(
        client.pair_device(exchange).await.unwrap_err().code(),
        tonic::Code::Unauthenticated
    );
    assert!(
        client
            .list_paired_devices(ListPairedDevicesRequest {})
            .await
            .unwrap()
            .into_inner()
            .devices
            .is_empty()
    );
}

fn spawn_hermetic(workspace: &std::path::Path) -> support::ServerProcess {
    support::spawn_on_free_port(|port| {
        Command::new(env!("CARGO_BIN_EXE_mimux-server"))
            .args(["--hermetic", "--port", &port.to_string()])
            .current_dir(workspace)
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
        Command::new(env!("CARGO_BIN_EXE_mimux-server"))
            .args(["--hermetic", "--port", &port.to_string()])
            .current_dir(workspace)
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
    let output = Command::new(env!("CARGO_BIN_EXE_mimux-server"))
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
    let (origin, code) = url.split_once("/#pair=").unwrap();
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
    let code = grant.url.split_once("#pair=").unwrap().1.to_owned();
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
    let expired = match first.state {
        Some(watch_pairing_response::State::ExpiresAtUnixSeconds(_)) => {
            tokio::time::timeout(std::time::Duration::from_secs(3), updates.message())
                .await
                .unwrap()
                .unwrap()
                .unwrap()
        }
        _ => first,
    };
    assert_eq!(
        expired.state,
        Some(watch_pairing_response::State::Expired(true))
    );
    assert!(updates.message().await.unwrap().is_none());
    for _ in 0..12 {
        let mut updates = support::streaming::Updates::<WatchPairingResponse>::new(
            transport.open(watch()).await.unwrap(),
        );
        assert_eq!(
            updates.message().await.unwrap().unwrap().state,
            Some(watch_pairing_response::State::Expired(true))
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
    let credential = grant.url.split_once("#pair=").unwrap().1.to_owned();
    let now = i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs(),
    )
    .unwrap();
    assert!((895..=900).contains(&(grant.expires_at_unix_seconds - now)));
    let watch_request = || {
        stream_open::Request::Pairing(WatchPairingRequest {
            credential: credential.clone(),
        })
    };
    assert_eq!(
        client
            .open_stream_connection(OpenStreamConnectionRequest {})
            .await
            .unwrap_err()
            .code(),
        tonic::Code::Unauthenticated
    );
    let bootstrap = client
        .open_stream_connection(host_request(OpenStreamConnectionRequest {}, &host))
        .await
        .unwrap()
        .into_inner();
    let transport = support::streaming::StreamConnection::connect(bootstrap, &origin)
        .await
        .unwrap();
    let mut updates = support::streaming::Updates::<WatchPairingResponse>::new(
        transport.open(watch_request()).await.unwrap(),
    );
    assert!(matches!(
        updates.message().await.unwrap().unwrap().state,
        Some(watch_pairing_response::State::ExpiresAtUnixSeconds(_))
    ));
    let mut exchange = tonic::Request::new(PairDeviceRequest {
        credential: credential.clone(),
        label: "Stream phone".to_owned(),
    });
    exchange
        .metadata_mut()
        .insert("origin", origin.parse().unwrap());
    let paired = client.pair_device(exchange).await.unwrap().into_inner();
    let completion = tokio::time::timeout(std::time::Duration::from_secs(2), updates.message())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(
        completion.state,
        Some(watch_pairing_response::State::Paired(PairingCompletion {
            device_id: paired.device_id,
            label: "Stream phone".to_owned()
        }))
    );
    assert!(updates.message().await.unwrap().is_none());
    let server = restart_hermetic(server, workspace.path());
    let mut client = anonymous_client(server.port()).await;
    let bootstrap = client
        .open_stream_connection(host_request(OpenStreamConnectionRequest {}, &host))
        .await
        .unwrap()
        .into_inner();
    let transport = support::streaming::StreamConnection::connect(
        bootstrap,
        &format!("http://127.0.0.1:{}", server.port()),
    )
    .await
    .unwrap();
    let mut restored = support::streaming::Updates::<WatchPairingResponse>::new(
        transport.open(watch_request()).await.unwrap(),
    );
    assert_eq!(
        restored.message().await.unwrap().unwrap().state,
        completion.state
    );
    assert!(restored.message().await.unwrap().is_none());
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
    assert!(matches!(
        ipv6_activity.next().await,
        Some(Ok(mimux_wire::streaming::StreamMessage::Binary(_)))
    ));
    // A failed second connection must not interrupt streams on the authenticated session.
    let mut activity = connection
        .open(stream_open::Request::Activity(true))
        .await
        .unwrap();
    assert!(matches!(
        activity.next().await,
        Some(Ok(mimux_wire::streaming::StreamMessage::Binary(_)))
    ));
}

async fn paired_terminal_stream(
    port: u16,
    origin: &str,
    cookie: &str,
) -> support::streaming::ClientStream {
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
    support::streaming::StreamConnection::connect(bootstrap, origin)
        .await
        .unwrap()
        .open(mimux_wire::pb::stream_open::Request::Terminal(true))
        .await
        .unwrap()
}
