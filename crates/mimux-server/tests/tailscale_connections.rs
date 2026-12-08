#![cfg(test)]
#![cfg(unix)]

use std::{os::unix::fs::PermissionsExt as _, path::Path, process::Stdio};

use mimux_wire::pb::{connection_service_client::ConnectionServiceClient, *};
use prost::Message as _;

use crate::support;

#[tokio::test]
async fn tailscale_rpcs_configure_and_pair_an_existing_https_connection() {
    let installation = installation();
    let server = spawn(installation.path());
    let mut client = ConnectionServiceClient::new(support::connect(server.port()).await);
    assert_eq!(
        status(&mut client).await,
        tailscale_access::State::Available(true)
    );
    let origin = "https://fixture.test.ts.net";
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
    let channel =
        tonic::transport::Endpoint::from_shared(format!("http://127.0.0.1:{}", server.port()))
            .unwrap()
            .origin(origin.parse().unwrap())
            .connect()
            .await
            .unwrap();
    let mut phone = ConnectionServiceClient::new(channel);
    let mut request = tonic::Request::new(PairDeviceRequest {
        credential: grant.credential,
        label: "HTTPS phone".to_owned(),
        credential_in_response: false,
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

fn installation() -> tempfile::TempDir {
    let binary = Path::new(env!("CARGO_BIN_EXE_mimux-dev"));
    let installation = tempfile::tempdir_in(binary.parent().unwrap()).unwrap();
    std::fs::hard_link(binary, installation.path().join("mimux-server")).unwrap();
    let cli = installation.path().join("mimux");
    std::fs::write(&cli, r#"#!/bin/sh
directory=$(dirname "$0")
printf '%s\n' "$*" >> "$directory/calls"
if [ "$4" != status ] && [ -f "$directory/mutation-exit" ]; then
  printf '%s\n' 'not installed offline MagicDNS too old' >&2
  exit "$(cat "$directory/mutation-exit")"
fi
case "$4" in
  status)
    cat "$directory/state"
    if [ -f "$directory/status-exit" ]; then exit "$(cat "$directory/status-exit")"; fi
    if grep -q '"state":"disabled"' "$directory/state"; then exit 3; fi
    if grep -q '"state":"conflict"' "$directory/state"; then exit 4; fi
    if grep -q '"state":"unavailable"' "$directory/state"; then exit 5; fi
    ;;
  enable)
    [ "$5" = --json ] || exit 2
    if grep -q '"state":"conflict"' "$directory/state"; then cat "$directory/state"; exit 4; fi
    if grep -q '"state":"unavailable"' "$directory/state"; then cat "$directory/state"; exit 5; fi
    printf '%s' '{"schema_version":1,"state":"enabled","url":"https://fixture.test.ts.net"}' > "$directory/state"
    cat "$directory/state"
    ;;
  disable)
    [ "$5" = --json ] || exit 2
    printf '%s' '{"schema_version":1,"state":"disabled"}' > "$directory/state"
    cat "$directory/state"
    ;;
  *) exit 2 ;;
esac
"#).unwrap();
    std::fs::set_permissions(cli, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::write(
        installation.path().join("state"),
        r#"{"schema_version":1,"state":"disabled"}"#,
    )
    .unwrap();
    support::migrate_data_home(&installation.path().join(".run/dev-state/data"));
    installation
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
