//! Pairing watches: expiry, completion, released slots, and recovery after a restart.

use mimux_models::connections::PairingState;

use super::{anonymous_client, host_request, pairing_state, restart_hermetic, spawn_hermetic};
use crate::support;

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
        passcode: None,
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
                passcode: None,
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
        credential_in_response: false,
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
