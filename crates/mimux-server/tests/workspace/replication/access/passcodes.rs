//! Device passcodes across both boxes: a passcode set on one locks the device on the other, an
//! unlock from one box opens the other, and a box that has not applied the passcode yet, as one
//! whose build parks it, treats the device as having none until it applies.

use mimux_wire::pb::{self, ErrorDetail, ErrorReason};
use prost::Message as _;

use super::{
    super::{DEVICES, Peer, Relay, STREAM_WAIT_MAX, peers, set_file_icon_theme, support},
    anonymous_connections, pair_device, pair_device_with_passcode, with_bearer,
};

/// A made-up passcode; a real one stays out of tests.
const PASSCODE: &str = "1234";
const PASSCODES: &str =
    "SELECT count(*) FROM paired_device_passcode WHERE passcode_salt IS NOT NULL";
const PARKED_PASSCODES: &str =
    "SELECT count(*) FROM replica_parked WHERE kind = 'core.paired_device_passcode'";

fn unlocked<T>(message: T, credential: &str, token: &str) -> tonic::Request<T> {
    let mut request = with_bearer(message, credential);
    request.metadata_mut().insert(
        mimux_wire::device_lock::UNLOCK_HEADER,
        token.parse().unwrap(),
    );
    request
}

async fn device_lock(peer: &Peer, credential: &str, token: Option<&str>) -> pb::DeviceLock {
    let request = pb::GetConnectionAuthenticationRequest {};
    let request = match token {
        Some(token) => unlocked(request, credential, token),
        None => with_bearer(request, credential),
    };
    anonymous_connections(peer.server.port())
        .await
        .get_connection_authentication(request)
        .await
        .unwrap()
        .into_inner()
        .device_lock()
}

async fn unlock(peer: &Peer, credential: &str) -> Result<pb::UnlockDeviceResponse, tonic::Status> {
    anonymous_connections(peer.server.port())
        .await
        .unlock_device(with_bearer(
            pb::UnlockDeviceRequest {
                passcode: PASSCODE.to_owned(),
            },
            credential,
        ))
        .await
        .map(tonic::Response::into_inner)
}

#[tokio::test]
async fn a_passcode_paired_on_one_box_locks_the_device_on_both_and_one_unlock_opens_both() {
    let relay = Relay::start().await;
    let (tower, gus) = peers(&relay).await;
    let (_, credential) = pair_device_with_passcode(&tower, Some(PASSCODE)).await;
    assert_eq!(gus.wait_for(PASSCODES, &1_i64).await, 1);
    assert_eq!(
        device_lock(&gus, &credential, None).await,
        pb::DeviceLock::Locked
    );

    let token = unlock(&tower, &credential).await.unwrap().unlock_token;

    assert_eq!(
        device_lock(&gus, &credential, Some(&token)).await,
        pb::DeviceLock::Unlocked
    );
    anonymous_connections(gus.server.port())
        .await
        .list_paired_devices(unlocked(
            pb::ListPairedDevicesRequest {},
            &credential,
            &token,
        ))
        .await
        .unwrap();
}

#[tokio::test]
async fn a_box_holding_the_passcode_parked_leaves_the_device_open_until_it_applies() {
    let relay = Relay::start().await;
    let (tower, gus) = peers(&relay).await;
    let (device, credential) = pair_device(&tower).await;
    assert_eq!(gus.wait_for(DEVICES, &1_i64).await, 1);
    gus.execute_statement(
        "CREATE TRIGGER hold_passcodes BEFORE INSERT ON paired_device_passcode \
         BEGIN SELECT RAISE(ABORT, 'the passcode is held for the test'); END",
    )
    .await;
    let bootstrap = anonymous_connections(gus.server.port())
        .await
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
        .set_paired_device_passcode(pb::SetPairedDevicePasscodeRequest {
            device_id: device,
            passcode: PASSCODE.to_owned(),
        })
        .await
        .unwrap();
    gus.sync().await;
    assert_eq!(gus.wait_for(PARKED_PASSCODES, &1_i64).await, 1);

    assert_eq!(
        device_lock(&tower, &credential, None).await,
        pb::DeviceLock::Locked
    );
    assert_eq!(
        device_lock(&gus, &credential, None).await,
        pb::DeviceLock::NotRequired
    );
    let not_set = unlock(&gus, &credential).await.unwrap_err();
    assert_eq!(not_set.code(), tonic::Code::FailedPrecondition);
    assert_eq!(
        ErrorDetail::decode(not_set.details()).unwrap().reason(),
        ErrorReason::DevicePasscodeNotSet
    );

    gus.execute_statement("DROP TRIGGER hold_passcodes").await;
    // A change here retries the parked passcode at once, rather than at the periodic retry.
    set_file_icon_theme(&gus, pb::FileIconTheme::Material).await;
    assert_eq!(gus.wait_for(PASSCODES, &1_i64).await, 1);
    let ended = tokio::time::timeout(STREAM_WAIT_MAX, async {
        while let Ok(Some(_)) = settings.message::<pb::WatchSystemSettingsResponse>().await {}
    })
    .await;
    assert!(
        ended.is_ok(),
        "gus ends the device's sessions as its passcode arrives"
    );
    assert_eq!(
        device_lock(&gus, &credential, None).await,
        pb::DeviceLock::Locked
    );
}
