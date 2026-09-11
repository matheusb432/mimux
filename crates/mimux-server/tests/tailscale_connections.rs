#![cfg(test)]

use std::{
    os::unix::fs::PermissionsExt as _,
    path::Path,
    process::{Command, Stdio},
};

use mimux_wire::pb::{connection_service_client::ConnectionServiceClient, *};

mod support;

#[tokio::test]
async fn tailscale_rpcs_configure_and_pair_an_existing_https_connection() {
    let installation = installation();
    let server = spawn(installation.path());
    let mut client = ConnectionServiceClient::new(support::connect(server.port()).await);
    assert_eq!(
        status(&mut client).await,
        get_tailscale_access_response::State::Available(true)
    );
    client
        .enable_tailscale_access(EnableTailscaleAccessRequest {})
        .await
        .unwrap();
    let origin = "https://fixture.test.ts.net";
    assert_eq!(
        status(&mut client).await,
        get_tailscale_access_response::State::HttpsOrigin(origin.to_owned())
    );
    let grant = client
        .issue_pairing_credential(IssuePairingCredentialRequest {
            origin: origin.to_owned(),
        })
        .await
        .unwrap()
        .into_inner();
    assert!(grant.url.starts_with("https://fixture.test.ts.net/#pair="));
    let channel =
        tonic::transport::Endpoint::from_shared(format!("http://127.0.0.1:{}", server.port()))
            .unwrap()
            .origin(origin.parse().unwrap())
            .connect()
            .await
            .unwrap();
    let mut phone = ConnectionServiceClient::new(channel);
    let mut request = tonic::Request::new(PairDeviceRequest {
        credential: grant.url.split_once("#pair=").unwrap().1.to_owned(),
        label: "HTTPS phone".to_owned(),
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
    client
        .disable_tailscale_access(DisableTailscaleAccessRequest {})
        .await
        .unwrap();
    assert_eq!(
        status(&mut client).await,
        get_tailscale_access_response::State::Available(true)
    );
    assert_eq!(
        client
            .issue_pairing_credential(IssuePairingCredentialRequest {
                origin: origin.to_owned()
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
        get_tailscale_access_response::State::Conflict(
            "Existing mapping belongs to another service.".to_owned()
        )
    );
    assert_eq!(
        client
            .enable_tailscale_access(EnableTailscaleAccessRequest {})
            .await
            .unwrap_err()
            .code(),
        tonic::Code::FailedPrecondition
    );
    assert_eq!(
        std::fs::read_to_string(installation.path().join("state")).unwrap(),
        conflict
    );
    std::fs::write(installation.path().join("state"), "invalid output").unwrap();
    assert!(matches!(
        status(&mut client).await,
        get_tailscale_access_response::State::Unavailable(_)
    ));
}

async fn status(
    client: &mut ConnectionServiceClient<support::Channel>,
) -> get_tailscale_access_response::State {
    client
        .get_tailscale_access(GetTailscaleAccessRequest {})
        .await
        .unwrap()
        .into_inner()
        .state
        .unwrap()
}

fn installation() -> tempfile::TempDir {
    let binary = Path::new(env!("CARGO_BIN_EXE_mimux-server"));
    let installation = tempfile::tempdir_in(binary.parent().unwrap()).unwrap();
    std::fs::hard_link(binary, installation.path().join("mimux-server")).unwrap();
    let cli = installation.path().join("mimux");
    std::fs::write(&cli, r#"#!/bin/sh
directory=$(dirname "$0")
printf '%s\n' "$*" >> "$directory/calls"
case "$4" in
  status) cat "$directory/state" ;;
  enable)
    if rg -q 'conflict' "$directory/state"; then
      printf '%s\n' 'Existing mapping belongs to another service.' >&2
      exit 5
    fi
    printf '%s' '{"schema_version":1,"state":"enabled","url":"https://fixture.test.ts.net"}' > "$directory/state"
    ;;
  disable) printf '%s' '{"schema_version":1,"state":"disabled"}' > "$directory/state" ;;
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
        Command::new(directory.join("mimux-server"))
            .args(["--hermetic", "--port", &port.to_string()])
            .current_dir(directory)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap()
    })
}
