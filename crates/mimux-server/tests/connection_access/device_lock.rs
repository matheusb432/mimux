//! Passcode-locked devices: pairing one with a passcode, what a locked device reaches, unlocking
//! and its attempt limit, unlock expiry, and setting or clearing a passcode from this computer.

use std::{io::Write as _, process::Stdio, time::Duration};

use mimux_wire::pb::{
    self, ErrorDetail, ErrorReason, connection_service_client::ConnectionServiceClient,
};
use prost::Message as _;
use tonic::Code;

use super::{anonymous_client, host_request, spawn_hermetic};
use crate::support;

/// A made-up passcode; a real one stays out of tests.
const PASSCODE: &str = "1234";
const STREAM_END_WAIT_MAX: Duration = Duration::from_secs(15);
/// How long the unlock tokens of the expiry tests last, which covers opening what they unlock on
/// a loaded machine.
const SHORT_UNLOCK_LIFETIME: jiff::SignedDuration = jiff::SignedDuration::from_secs(8);

/// A hermetic server with this computer's credential.
struct Server {
    server: support::ServerProcess,
    host: mimux_models::connections::ConnectionCredential,
    data_home: std::path::PathBuf,
    workspace: tempfile::TempDir,
}

impl Server {
    fn start() -> Self {
        let workspace = tempfile::tempdir().unwrap();
        let data_home = workspace.path().join(".run/dev-state/data");
        support::migrate_data_home(&data_home);
        let server = spawn_hermetic(workspace.path());
        let host =
            mimux_infra::connections::read_host_credential(&data_home.join("mimux")).unwrap();
        Self {
            server,
            host,
            data_home,
            workspace,
        }
    }

    fn origin(&self) -> String {
        format!("http://127.0.0.1:{}", self.server.port())
    }

    async fn client(&self) -> ConnectionServiceClient<tonic::transport::Channel> {
        anonymous_client(self.server.port()).await
    }

    /// Pairs a device as a phone does, with `passcode` when given, returning its ID and
    /// credential.
    async fn pair(&self, passcode: Option<&str>) -> (String, String) {
        let grant = self
            .client()
            .await
            .issue_pairing_credential(host_request(
                pb::IssuePairingCredentialRequest {
                    origin: self.origin(),
                    passcode: passcode.map(str::to_owned),
                },
                &self.host,
            ))
            .await
            .unwrap()
            .into_inner();
        self.exchange(grant.credential).await
    }

    /// Exchanges the pairing `code` as a phone's page does, returning the device's ID and
    /// credential.
    async fn exchange(&self, code: String) -> (String, String) {
        let mut pair = tonic::Request::new(pb::PairDeviceRequest {
            credential: code,
            label: "Test phone".to_owned(),
            credential_in_response: true,
        });
        pair.metadata_mut()
            .insert("origin", self.origin().parse().unwrap());
        let paired = self
            .client()
            .await
            .pair_device(pair)
            .await
            .unwrap()
            .into_inner();
        (paired.device_id, paired.device_credential)
    }

    async fn authentication(
        &self,
        credential: &str,
        unlock: Option<&str>,
    ) -> pb::GetConnectionAuthenticationResponse {
        self.client()
            .await
            .get_connection_authentication(device_request(
                pb::GetConnectionAuthenticationRequest {},
                credential,
                unlock,
            ))
            .await
            .unwrap()
            .into_inner()
    }

    async fn unlock(
        &self,
        credential: &str,
        passcode: &str,
    ) -> Result<pb::UnlockDeviceResponse, tonic::Status> {
        self.client()
            .await
            .unlock_device(device_request(
                pb::UnlockDeviceRequest {
                    passcode: passcode.to_owned(),
                },
                credential,
                None,
            ))
            .await
            .map(tonic::Response::into_inner)
    }

    async fn list_devices(
        &self,
        credential: &str,
        unlock: Option<&str>,
    ) -> Result<Vec<pb::PairedDevice>, tonic::Status> {
        self.client()
            .await
            .list_paired_devices(device_request(
                pb::ListPairedDevicesRequest {},
                credential,
                unlock,
            ))
            .await
            .map(|response| response.into_inner().devices)
    }

    /// Opens a settings stream as the device, and reads its first message.
    async fn settings_stream(
        &self,
        credential: &str,
        unlock: Option<&str>,
    ) -> (
        support::streaming::StreamConnection,
        support::streaming::ClientStream,
    ) {
        let bootstrap = self
            .client()
            .await
            .open_stream_connection(device_request(
                pb::OpenStreamConnectionRequest {},
                credential,
                unlock,
            ))
            .await
            .unwrap()
            .into_inner();
        let connection = support::streaming::StreamConnection::connect(bootstrap, &self.origin())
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
        (connection, settings)
    }

    async fn set_passcode(&self, device_id: &str, passcode: &str) {
        self.client()
            .await
            .set_paired_device_passcode(host_request(
                pb::SetPairedDevicePasscodeRequest {
                    device_id: device_id.to_owned(),
                    passcode: passcode.to_owned(),
                },
                &self.host,
            ))
            .await
            .unwrap();
    }

    /// An unlock token for the device that lasts `lifetime` from once its unlock key is read,
    /// signed with that key as `UnlockDevice` signs one, and when it expires. Tokens keep whole
    /// seconds, so the expiry rounds up to the next one.
    async fn unlock_token(
        &self,
        device_id: &str,
        lifetime: jiff::SignedDuration,
    ) -> (
        mimux_models::connections::device_lock::UnlockToken,
        jiff::Timestamp,
    ) {
        let pool = mimux_infra::db::build_runtime_pool(&mimux_infra::db::database_path_in(
            &self.data_home,
        ))
        .await
        .unwrap();
        let key: Vec<u8> =
            sqlx::query_scalar("SELECT unlock_key FROM paired_device_passcode WHERE device_id = ?")
                .bind(device_id)
                .fetch_one(&pool)
                .await
                .unwrap();
        pool.close().await;
        let expires_at =
            jiff::Timestamp::from_second((jiff::Timestamp::now() + lifetime).as_second() + 1)
                .unwrap();
        let token = mimux_infra::connections::issue_unlock_token(
            &mimux_models::connections::PairedDeviceId::parse(device_id.to_owned()).unwrap(),
            &key.try_into().unwrap(),
            expires_at,
        )
        .unwrap();
        (token, expires_at)
    }
}

/// A request a device makes with its bearer credential and, when given, its unlock token.
fn device_request<T>(message: T, credential: &str, unlock: Option<&str>) -> tonic::Request<T> {
    let mut request = tonic::Request::new(message);
    request.metadata_mut().insert(
        "authorization",
        format!("Bearer {credential}").parse().unwrap(),
    );
    if let Some(token) = unlock {
        request.metadata_mut().insert(
            mimux_wire::device_lock::UNLOCK_HEADER,
            token.parse().unwrap(),
        );
    }
    request
}

fn detail(status: &tonic::Status) -> ErrorDetail {
    ErrorDetail::decode(status.details()).unwrap()
}

fn assert_refused(status: &tonic::Status, code: Code, reason: ErrorReason) {
    assert_eq!(status.code(), code, "{status:?}");
    assert_eq!(detail(status).reason(), reason, "{status:?}");
}

async fn stream_ends(settings: &mut support::streaming::ClientStream) -> bool {
    tokio::time::timeout(STREAM_END_WAIT_MAX, async {
        while let Ok(Some(_)) = settings.message::<pb::WatchSystemSettingsResponse>().await {}
    })
    .await
    .is_ok()
}

#[tokio::test]
async fn a_device_paired_with_a_passcode_reaches_nothing_but_unlocking_until_it_unlocks() {
    let server = Server::start();
    let (device_id, credential) = server.pair(Some(PASSCODE)).await;

    let locked = server.authentication(&credential, None).await;
    assert!(locked.authenticated);
    assert_eq!(locked.device_lock(), pb::DeviceLock::Locked);
    assert_eq!(locked.device_id.as_deref(), Some(device_id.as_str()));
    assert_eq!(locked.machine_name.as_deref(), Some(support::HOST_NAME));
    assert_eq!(locked.workspace_peers, []);

    let refused = server.list_devices(&credential, None).await.unwrap_err();
    assert_refused(&refused, Code::PermissionDenied, ErrorReason::DeviceLocked);
    let refused = server
        .client()
        .await
        .open_stream_connection(device_request(
            pb::OpenStreamConnectionRequest {},
            &credential,
            Some("bm90LWEtdG9rZW4"),
        ))
        .await
        .unwrap_err();
    assert_refused(&refused, Code::PermissionDenied, ErrorReason::DeviceLocked);
    let preview = reqwest::Client::new()
        .get(format!(
            "{}{}",
            server.origin(),
            mimux_wire::file_preview::PATH
        ))
        .bearer_auth(&credential)
        .send()
        .await
        .unwrap();
    assert_eq!(preview.status(), reqwest::StatusCode::FORBIDDEN);
    assert_eq!(
        preview
            .headers()
            .get(mimux_wire::device_lock::ERROR_REASON_HEADER)
            .unwrap(),
        mimux_wire::device_lock::ERROR_REASON_HEADER_DEVICE_LOCKED
    );

    let wrong = server.unlock(&credential, "9999").await.unwrap_err();
    assert_refused(
        &wrong,
        Code::PermissionDenied,
        ErrorReason::DevicePasscodeWrong,
    );
    let malformed = server.unlock(&credential, "12").await.unwrap_err();
    assert_eq!(malformed.code(), Code::InvalidArgument);
    let unlocked = server.unlock(&credential, PASSCODE).await.unwrap();
    let now = jiff::Timestamp::now().as_second();
    assert!(
        (now + 11 * 3600..=now + 12 * 3600).contains(&unlocked.expires_at_unix_seconds),
        "{}",
        unlocked.expires_at_unix_seconds
    );
    let token = Some(unlocked.unlock_token.as_str());

    assert_eq!(
        server
            .authentication(&credential, token)
            .await
            .device_lock(),
        pb::DeviceLock::Unlocked
    );
    let devices = server.list_devices(&credential, token).await.unwrap();
    assert!(devices[0].passcode_required);
    let (_connection, _settings) = server.settings_stream(&credential, token).await;
}

#[tokio::test]
async fn an_unlocked_passcode_device_neither_pairs_devices_nor_receives_push() {
    let server = Server::start();
    let (_, credential) = server.pair(Some(PASSCODE)).await;
    let unlocked = server.unlock(&credential, PASSCODE).await.unwrap();
    let token = Some(unlocked.unlock_token.as_str());

    let pairing = server
        .client()
        .await
        .issue_pairing_credential(device_request(
            pb::IssuePairingCredentialRequest {
                origin: server.origin(),
                passcode: None,
            },
            &credential,
            token,
        ))
        .await
        .unwrap_err();
    assert_refused(
        &pairing,
        Code::PermissionDenied,
        ErrorReason::DevicePasscodeRefusesPairing,
    );
    let push = pb::push_notification_service_client::PushNotificationServiceClient::new(
        tonic::transport::Endpoint::from_shared(server.origin())
            .unwrap()
            .connect()
            .await
            .unwrap(),
    )
    .register_push_subscription(device_request(
        pb::RegisterPushSubscriptionRequest::default(),
        &credential,
        token,
    ))
    .await
    .unwrap_err();
    assert_refused(
        &push,
        Code::PermissionDenied,
        ErrorReason::PushRefusedForPasscodeDevice,
    );
}

#[tokio::test]
async fn wrong_passcodes_exhaust_the_devices_attempts_on_this_box() {
    let server = Server::start();
    let (_, credential) = server.pair(Some(PASSCODE)).await;

    for _ in 0..5 {
        let wrong = server.unlock(&credential, "9999").await.unwrap_err();
        assert_eq!(detail(&wrong).reason(), ErrorReason::DevicePasscodeWrong);
    }
    let exhausted = server.unlock(&credential, PASSCODE).await.unwrap_err();

    assert_refused(
        &exhausted,
        Code::ResourceExhausted,
        ErrorReason::DeviceUnlockAttemptsExhausted,
    );
    let retry_after = detail(&exhausted).retry_after_seconds.unwrap();
    assert!((800..=900).contains(&retry_after), "{retry_after}");
}

#[tokio::test]
async fn an_unlocked_stream_ends_when_its_unlock_token_expires() {
    let server = Server::start();
    let (device_id, credential) = server.pair(Some(PASSCODE)).await;
    let (token, _) = server.unlock_token(&device_id, SHORT_UNLOCK_LIFETIME).await;

    let (_connection, mut settings) = server
        .settings_stream(&credential, Some(token.expose()))
        .await;

    assert!(
        stream_ends(&mut settings).await,
        "the stream outlived its token"
    );
    assert_eq!(
        server
            .authentication(&credential, Some(token.expose()))
            .await
            .device_lock(),
        pb::DeviceLock::Locked
    );
}

#[tokio::test]
async fn only_this_computer_sets_or_clears_a_passcode_and_either_ends_the_devices_sessions() {
    let server = Server::start();
    let (device_id, credential) = server.pair(None).await;
    let open = server.authentication(&credential, None).await;
    assert_eq!(open.device_lock(), pb::DeviceLock::NotRequired);
    assert_eq!(open.passcode_cleared_at_unix_seconds, None);
    let not_set = server.unlock(&credential, PASSCODE).await.unwrap_err();
    assert_refused(
        &not_set,
        Code::FailedPrecondition,
        ErrorReason::DevicePasscodeNotSet,
    );
    let own = server
        .client()
        .await
        .set_paired_device_passcode(device_request(
            pb::SetPairedDevicePasscodeRequest {
                device_id: device_id.clone(),
                passcode: PASSCODE.to_owned(),
            },
            &credential,
            None,
        ))
        .await
        .unwrap_err();
    assert_eq!(own.code(), Code::PermissionDenied);
    let bound = server
        .client()
        .await
        .issue_pairing_credential(device_request(
            pb::IssuePairingCredentialRequest {
                origin: server.origin(),
                passcode: Some(PASSCODE.to_owned()),
            },
            &credential,
            None,
        ))
        .await
        .unwrap_err();
    assert_eq!(bound.code(), Code::PermissionDenied);

    let (_connection, mut settings) = server.settings_stream(&credential, None).await;
    server.set_passcode(&device_id, PASSCODE).await;
    assert!(
        stream_ends(&mut settings).await,
        "setting a passcode ends sessions"
    );
    assert_eq!(
        server.authentication(&credential, None).await.device_lock(),
        pb::DeviceLock::Locked
    );

    let token = server
        .unlock(&credential, PASSCODE)
        .await
        .unwrap()
        .unlock_token;
    let (_connection, mut settings) = server.settings_stream(&credential, Some(&token)).await;
    server
        .client()
        .await
        .clear_paired_device_passcode(host_request(
            pb::ClearPairedDevicePasscodeRequest {
                device_id: device_id.clone(),
            },
            &server.host,
        ))
        .await
        .unwrap();
    assert!(
        stream_ends(&mut settings).await,
        "clearing a passcode ends sessions"
    );
    let cleared = server.authentication(&credential, Some(&token)).await;
    assert_eq!(cleared.device_lock(), pb::DeviceLock::NotRequired);
    assert!(cleared.passcode_cleared_at_unix_seconds.is_some());
    assert!(!server.list_devices(&credential, None).await.unwrap()[0].passcode_required);
    let not_set = server.unlock(&credential, PASSCODE).await.unwrap_err();
    assert_refused(
        &not_set,
        Code::FailedPrecondition,
        ErrorReason::DevicePasscodeNotSet,
    );
}

#[tokio::test]
async fn a_preview_opened_while_unlocked_closes_when_its_unlock_token_expires() {
    let server = Server::start();
    let (device_id, credential) = server.pair(Some(PASSCODE)).await;
    let (token, expires_at) = server.unlock_token(&device_id, SHORT_UNLOCK_LIFETIME).await;
    let path = server.workspace.path().join("note.html");
    std::fs::write(&path, "<p>Note</p>").unwrap();
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let mount = mimux_wire::file_preview::FilePreviewRequest {
        path: path.to_str().unwrap().to_owned(),
    }
    .mount_url();
    let mounted = client
        .get(format!("{}{mount}", server.origin()))
        .bearer_auth(&credential)
        .header(mimux_wire::device_lock::UNLOCK_HEADER, token.expose())
        .send()
        .await
        .unwrap();
    assert_eq!(mounted.status(), reqwest::StatusCode::OK);
    let preview = reqwest::Url::parse(&server.origin())
        .unwrap()
        .join(&mounted.text().await.unwrap())
        .unwrap();
    let before = client.get(preview.clone()).send().await.unwrap();
    assert_eq!(before.status(), reqwest::StatusCode::OK);

    let remaining = jiff::Timestamp::now().duration_until(expires_at);
    tokio::time::sleep(remaining.unsigned_abs() + Duration::from_millis(200)).await;

    let after = client.get(preview).send().await.unwrap();
    assert_eq!(after.status(), reqwest::StatusCode::GONE);
}

#[tokio::test]
async fn a_locked_bearer_credential_stays_locked_beside_another_devices_cookie() {
    let server = Server::start();
    let (_, locked) = server.pair(Some(PASSCODE)).await;
    let (_, open) = server.pair(None).await;
    let with_cookie = |bearer: Option<&str>| {
        let mut request = tonic::Request::new(pb::ListPairedDevicesRequest {});
        let metadata = request.metadata_mut();
        if let Some(bearer) = bearer {
            metadata.insert("authorization", format!("Bearer {bearer}").parse().unwrap());
        }
        metadata.insert("cookie", format!("mimux_session={open}").parse().unwrap());
        metadata.insert("origin", server.origin().parse().unwrap());
        request
    };

    let cookie_alone = server
        .client()
        .await
        .list_paired_devices(with_cookie(None))
        .await;
    let beside_locked = server
        .client()
        .await
        .list_paired_devices(with_cookie(Some(&locked)))
        .await;

    assert!(cookie_alone.is_ok(), "{cookie_alone:?}");
    assert_refused(
        &beside_locked.unwrap_err(),
        Code::PermissionDenied,
        ErrorReason::DeviceLocked,
    );
}

#[tokio::test]
async fn the_pair_command_binds_its_code_to_the_passcode_on_its_standard_input() {
    let server = Server::start();
    let mut command = support::server_command(server.workspace.path(), &[])
        .args([
            "connections",
            "--port",
            &server.server.port().to_string(),
            "--data-directory",
        ])
        .arg(server.data_home.join("mimux"))
        .args(["pair", "--via", "local", "--json", "--passcode-stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    command
        .stdin
        .take()
        .unwrap()
        .write_all(PASSCODE.as_bytes())
        .unwrap();
    let output = command.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let (_, code) =
        mimux_models::connections::parse_pairing_url(report["url"].as_str().unwrap()).unwrap();

    let (_, credential) = server.exchange(code.expose().to_owned()).await;

    assert_eq!(
        server.authentication(&credential, None).await.device_lock(),
        pb::DeviceLock::Locked
    );
    assert!(server.unlock(&credential, PASSCODE).await.is_ok());
}

#[tokio::test]
async fn this_computer_has_nothing_to_unlock_and_no_unknown_device_to_lock() {
    let server = Server::start();

    let host_unlock = server
        .client()
        .await
        .unlock_device(host_request(
            pb::UnlockDeviceRequest {
                passcode: PASSCODE.to_owned(),
            },
            &server.host,
        ))
        .await
        .unwrap_err();
    assert_eq!(host_unlock.code(), Code::FailedPrecondition);
    let unknown = server
        .client()
        .await
        .set_paired_device_passcode(host_request(
            pb::SetPairedDevicePasscodeRequest {
                device_id: "ab".repeat(16),
                passcode: PASSCODE.to_owned(),
            },
            &server.host,
        ))
        .await
        .unwrap_err();
    assert_eq!(unknown.code(), Code::NotFound);
}
