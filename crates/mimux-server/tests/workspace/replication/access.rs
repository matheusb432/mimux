//! Paired devices across both boxes, their revocation, the gateways each box announces, and the
//! record stream's refusal of devices.

use std::time::{Duration, Instant};

use mimux_wire::pb;

use super::{DEVICES, Peer, Relay, STREAM_WAIT_MAX, peers, support, tailscale_origin};

mod passcodes;

/// Pairs a device with `peer` the way a phone does, returning its ID and credential.
async fn pair_device(peer: &Peer) -> (String, String) {
    pair_device_with_passcode(peer, None).await
}

/// Pairs a device with `peer` the way a phone does, locked behind `passcode` when given,
/// returning its ID and credential.
async fn pair_device_with_passcode(peer: &Peer, passcode: Option<&str>) -> (String, String) {
    let origin = format!("http://127.0.0.1:{}", peer.server.port());
    let mut connections =
        pb::connection_service_client::ConnectionServiceClient::new(peer.channel().await);
    let grant = connections
        .issue_pairing_credential(pb::IssuePairingCredentialRequest {
            origin: origin.clone(),
            passcode: passcode.map(str::to_owned),
        })
        .await
        .unwrap()
        .into_inner();
    let mut pair = tonic::Request::new(pb::PairDeviceRequest {
        credential: grant.credential,
        label: "Test phone".to_owned(),
        credential_in_response: true,
    });
    pair.metadata_mut()
        .insert("origin", origin.parse().unwrap());
    let paired = connections.pair_device(pair).await.unwrap().into_inner();
    (paired.device_id, paired.device_credential)
}

fn with_bearer<T>(message: T, credential: &str) -> tonic::Request<T> {
    let mut request = tonic::Request::new(message);
    request.metadata_mut().insert(
        "authorization",
        format!("Bearer {credential}").parse().unwrap(),
    );
    request
}

async fn anonymous_connections(
    port: u16,
) -> pb::connection_service_client::ConnectionServiceClient<tonic::transport::Channel> {
    let channel = tonic::transport::Endpoint::from_shared(format!("http://127.0.0.1:{port}"))
        .unwrap()
        .connect()
        .await
        .unwrap();
    pb::connection_service_client::ConnectionServiceClient::new(channel)
}

#[tokio::test]
async fn a_device_paired_on_one_box_works_on_both_until_either_revokes_it() {
    let relay = Relay::start().await;
    let (tower, gus) = peers(&relay).await;
    let (device, credential) = pair_device(&tower).await;
    assert_eq!(gus.wait_for(DEVICES, &1_i64).await, 1);

    let mut gus_connections = anonymous_connections(gus.server.port()).await;
    let authenticated = gus_connections
        .get_connection_authentication(with_bearer(
            pb::GetConnectionAuthenticationRequest {},
            &credential,
        ))
        .await
        .unwrap()
        .into_inner();
    assert!(authenticated.authenticated, "gus accepts tower's pairing");
    let bootstrap = gus_connections
        .open_stream_connection(with_bearer(pb::OpenStreamConnectionRequest {}, &credential))
        .await
        .unwrap()
        .into_inner();
    let connection = support::streaming::StreamConnection::connect(
        bootstrap,
        &format!("http://127.0.0.1:{}", gus.server.port()),
    )
    .await
    .unwrap();
    let mut settings = connection
        .open(pb::stream_open::Request::SystemSettings(
            pb::WatchSystemSettingsRequest::default(),
        ))
        .await
        .unwrap();
    assert!(matches!(
        settings.message::<pb::WatchSystemSettingsResponse>().await,
        Ok(Some(_))
    ));

    pb::connection_service_client::ConnectionServiceClient::new(tower.channel().await)
        .revoke_paired_device(pb::RevokePairedDeviceRequest {
            device_id: device.clone(),
        })
        .await
        .unwrap();

    let ended = tokio::time::timeout(STREAM_WAIT_MAX, async {
        while let Ok(Some(_)) = settings.message::<pb::WatchSystemSettingsResponse>().await {}
    })
    .await;
    assert!(ended.is_ok(), "gus ends the revoked device's stream");
    assert_eq!(gus.wait_for(DEVICES, &0_i64).await, 0);
    let refused = gus_connections
        .get_connection_authentication(with_bearer(
            pb::GetConnectionAuthenticationRequest {},
            &credential,
        ))
        .await
        .unwrap()
        .into_inner();
    assert!(!refused.authenticated);
}

/// The peers `peer` tells its clients about, once one announced where it serves the app.
async fn announced_gateways(peer: &Peer) -> Vec<pb::WorkspaceGateway> {
    let mut connections =
        pb::connection_service_client::ConnectionServiceClient::new(peer.channel().await);
    let deadline = Instant::now() + STREAM_WAIT_MAX;
    loop {
        let gateways = connections
            .get_connection_authentication(pb::GetConnectionAuthenticationRequest {})
            .await
            .unwrap()
            .into_inner()
            .workspace_peers;
        if gateways.iter().any(|gateway| gateway.origin.is_some()) || Instant::now() > deadline {
            return gateways;
        }
        peer.sync().await;
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

#[tokio::test]
async fn each_box_tells_its_clients_where_the_other_serves_the_app() {
    let relay = Relay::start().await;
    let (tower, gus) = peers(&relay).await;
    for (peer, other) in [(&tower, "gus"), (&gus, "tower")] {
        let gateways = announced_gateways(peer).await;
        assert_eq!(
            gateways,
            [pb::WorkspaceGateway {
                machine_name: other.to_owned(),
                origin: Some(tailscale_origin(other)),
                wake: pb::RemoteHostWake::Unconfigured.into(),
            }]
        );
    }

    let anonymous = anonymous_connections(tower.server.port())
        .await
        .get_connection_authentication(pb::GetConnectionAuthenticationRequest {})
        .await
        .unwrap()
        .into_inner();
    assert!(
        anonymous.workspace_peers.is_empty(),
        "a caller the box does not recognize learns nothing about its peers"
    );
}

#[tokio::test]
async fn a_paired_device_cannot_read_the_record_stream() {
    let relay = Relay::start().await;
    let (tower, _gus) = peers(&relay).await;
    let (_, credential) = pair_device(&tower).await;
    let bootstrap = anonymous_connections(tower.server.port())
        .await
        .open_stream_connection(with_bearer(pb::OpenStreamConnectionRequest {}, &credential))
        .await
        .unwrap()
        .into_inner();
    let connection = support::streaming::StreamConnection::connect(
        bootstrap,
        &format!("http://127.0.0.1:{}", tower.server.port()),
    )
    .await
    .unwrap();
    let mut records = connection
        .open(pb::stream_open::Request::Workspace(
            pb::WatchWorkspaceRequest::default(),
        ))
        .await
        .unwrap();
    let answer = tokio::time::timeout(
        STREAM_WAIT_MAX,
        records.message::<pb::WatchWorkspaceResponse>(),
    )
    .await
    .unwrap();
    assert!(
        !matches!(answer, Ok(Some(_))),
        "a paired device read workspace records: {answer:?}"
    );
}

async fn revoke(peer: &Peer, device: &str) {
    pb::connection_service_client::ConnectionServiceClient::new(peer.channel().await)
        .revoke_paired_device(pb::RevokePairedDeviceRequest {
            device_id: device.to_owned(),
        })
        .await
        .unwrap();
}

/// Revoking a device wakes the record stream at once rather than at the store's next poll, so
/// each revocation reaches the other box well within the poll's interval.
#[tokio::test]
async fn a_revocation_reaches_the_other_box_without_waiting_for_the_store_poll() {
    let relay = Relay::start().await;
    let (tower, gus) = peers(&relay).await;
    let mut devices = Vec::new();
    for _ in 0..3 {
        devices.push(pair_device(&tower).await.0);
    }
    assert_eq!(gus.wait_for(DEVICES, &3_i64).await, 3);

    for (revoked, device) in devices.iter().enumerate() {
        let started = Instant::now();
        revoke(&tower, device).await;
        let remaining = 2 - i64::try_from(revoked).unwrap();
        assert_eq!(gus.wait_for(DEVICES, &remaining).await, remaining);
        assert!(
            started.elapsed() < Duration::from_millis(2_500),
            "revocation {revoked} took {:?}",
            started.elapsed()
        );
    }
}

/// Asks the box to sync with its peers every few heartbeats until `stop`.
async fn resync_until(channel: support::Channel, stop: tokio_util::sync::CancellationToken) {
    let mut client = pb::workspace_service_client::WorkspaceServiceClient::new(channel);
    while !stop.is_cancelled() {
        let _ = client
            .sync_workspace_peers(pb::SyncWorkspacePeersRequest {})
            .await;
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
}

/// Sync requests reconnect the box to its peer while it waits for records, but never cut a page
/// short between applying it and ending the sessions of the devices it removed.
#[tokio::test]
async fn a_revocation_ends_the_devices_sessions_while_the_box_keeps_resyncing() {
    let relay = Relay::start().await;
    let (tower, gus) = peers(&relay).await;
    let (device, credential) = pair_device(&tower).await;
    assert_eq!(gus.wait_for(DEVICES, &1_i64).await, 1);
    let mut gus_connections = anonymous_connections(gus.server.port()).await;
    let bootstrap = gus_connections
        .open_stream_connection(with_bearer(pb::OpenStreamConnectionRequest {}, &credential))
        .await
        .unwrap()
        .into_inner();
    let connection = support::streaming::StreamConnection::connect(
        bootstrap,
        &format!("http://127.0.0.1:{}", gus.server.port()),
    )
    .await
    .unwrap();
    let mut settings = connection
        .open(pb::stream_open::Request::SystemSettings(
            pb::WatchSystemSettingsRequest::default(),
        ))
        .await
        .unwrap();
    assert!(matches!(
        settings.message::<pb::WatchSystemSettingsResponse>().await,
        Ok(Some(_))
    ));

    let resyncing = tokio_util::sync::CancellationToken::new();
    let syncs = tokio::spawn(resync_until(gus.channel().await, resyncing.clone()));
    revoke(&tower, &device).await;

    let ended = tokio::time::timeout(STREAM_WAIT_MAX, async {
        while let Ok(Some(_)) = settings.message::<pb::WatchSystemSettingsResponse>().await {}
    })
    .await;
    resyncing.cancel();
    syncs.await.unwrap();
    assert!(ended.is_ok(), "gus ends the revoked device's stream");
    assert_eq!(gus.scalar::<i64>(DEVICES).await, 0);
}
