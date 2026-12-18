//! Credentials of pages served by another origin or by this box, and the preflights that admit
//! them.

use super::{anonymous_client, host_request, spawn_hermetic};
use crate::support;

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
    let mut client = anonymous_client(server.port()).await;
    let grant = client
        .issue_pairing_credential(host_request(
            IssuePairingCredentialRequest {
                origin: server_origin.clone(),
                passcode: None,
            },
            &host,
        ))
        .await
        .unwrap()
        .into_inner();
    let mut pair = tonic::Request::new(PairDeviceRequest {
        credential: grant.credential,
        label: "Test phone".to_owned(),
        credential_in_response: false,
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

#[tokio::test]
async fn a_page_from_another_host_of_the_site_reads_the_client_its_build_and_its_policy() {
    let workspace = tempfile::tempdir().unwrap();
    support::migrate_data_home(&workspace.path().join(".run/dev-state/data"));
    let server = spawn_hermetic(workspace.path());
    let server_origin = format!("http://127.0.0.1:{}", server.port());
    let page_origin = format!("http://127.0.0.1:{}", server.port().wrapping_add(1));
    let shell_for = |origin: &str| {
        reqwest::Client::new()
            .get(format!("{server_origin}/index.html"))
            .header("origin", origin)
            .send()
    };

    let shell = shell_for(&page_origin).await.unwrap();

    assert!(shell.status().is_success());
    let headers = shell.headers();
    assert_eq!(
        headers.get("access-control-allow-origin").unwrap(),
        page_origin.as_str()
    );
    assert!(headers.get("access-control-allow-credentials").is_none());
    let exposed = headers
        .get("access-control-expose-headers")
        .unwrap()
        .to_str()
        .unwrap();
    for shell_header in [
        "x-mimux-build-version",
        "x-mimux-build-commit",
        "x-mimux-build-committed-at",
        "content-security-policy",
    ] {
        assert!(
            exposed.split(',').any(|name| name.trim() == shell_header),
            "{exposed}"
        );
    }
    let policy = headers
        .get("content-security-policy")
        .unwrap()
        .to_str()
        .unwrap();
    assert!(
        policy.contains("script-src 'self' 'wasm-unsafe-eval'"),
        "{policy}"
    );
    // The service worker matches cached assets by `Vary`, so assets must not vary by origin.
    assert!(
        headers
            .get_all("vary")
            .iter()
            .all(|value| !value.to_str().unwrap().contains("origin"))
    );
    let foreign = shell_for("http://attacker.invalid").await.unwrap();
    assert!(foreign.status().is_success());
    assert!(
        foreign
            .headers()
            .get("access-control-allow-origin")
            .is_none()
    );
}

#[tokio::test]
async fn a_page_from_another_origin_keeps_a_bearer_credential_only_its_pages_send() {
    use mimux_wire::pb::*;
    let workspace = tempfile::tempdir().unwrap();
    let data_home = workspace.path().join(".run/dev-state/data");
    support::migrate_data_home(&data_home);
    let server = spawn_hermetic(workspace.path());
    let server_origin = format!("http://127.0.0.1:{}", server.port());
    let page_origin = &format!("http://127.0.0.1:{}", server.port().wrapping_add(1));
    let host = mimux_infra::connections::read_host_credential(&data_home.join("mimux")).unwrap();
    let mut client = anonymous_client(server.port()).await;
    let grant = client
        .issue_pairing_credential(host_request(
            IssuePairingCredentialRequest {
                origin: server_origin.clone(),
                passcode: None,
            },
            &host,
        ))
        .await
        .unwrap()
        .into_inner();
    let mut pair = tonic::Request::new(PairDeviceRequest {
        credential: grant.credential,
        label: "Test phone".to_owned(),
        credential_in_response: true,
    });
    pair.metadata_mut()
        .insert("origin", page_origin.parse().unwrap());
    let paired = client.pair_device(pair).await.unwrap();
    assert!(paired.metadata().get("set-cookie").is_none());
    let authorization = format!("Bearer {}", paired.into_inner().device_credential);
    let from = |origin: Option<&str>| {
        let mut request = tonic::Request::new(ListPairedDevicesRequest {});
        request
            .metadata_mut()
            .insert("authorization", authorization.parse().unwrap());
        if let Some(origin) = origin {
            request
                .metadata_mut()
                .insert("origin", origin.parse().unwrap());
        }
        request
    };
    let devices = client
        .list_paired_devices(from(Some(page_origin)))
        .await
        .unwrap()
        .into_inner()
        .devices;
    assert_eq!(&devices[0].origin, page_origin);
    assert_eq!(
        client
            .list_paired_devices(from(Some(&server_origin)))
            .await
            .unwrap_err()
            .code(),
        tonic::Code::Unauthenticated
    );
    client.list_paired_devices(from(None)).await.unwrap();
    let mut authenticate = tonic::Request::new(GetConnectionAuthenticationRequest {});
    authenticate
        .metadata_mut()
        .insert("authorization", authorization.parse().unwrap());
    let authentication = mimux_models::connections::ConnectionAuthentication::try_from(
        client
            .get_connection_authentication(authenticate)
            .await
            .unwrap()
            .into_inner(),
    )
    .unwrap();
    assert!(
        matches!(
            &authentication.access,
            mimux_models::connections::ConnectionAuthenticationAccess::Authenticated {
                device: Some(_),
                machine: Some(machine),
                workspace_peers,
                ..
            } if machine.as_ref() == support::HOST_NAME && workspace_peers.is_empty()
        ),
        "{authentication:?}"
    );
    let mut open = tonic::Request::new(OpenStreamConnectionRequest {});
    open.metadata_mut()
        .insert("authorization", authorization.parse().unwrap());
    open.metadata_mut()
        .insert("origin", page_origin.parse().unwrap());
    let bootstrap = client
        .open_stream_connection(open)
        .await
        .unwrap()
        .into_inner();
    support::streaming::StreamConnection::connect(bootstrap, page_origin)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_page_this_box_served_keeps_its_credential_and_cookie_which_admits_it_past_a_stale_one() {
    use mimux_wire::pb::*;
    let workspace = tempfile::tempdir().unwrap();
    let data_home = workspace.path().join(".run/dev-state/data");
    support::migrate_data_home(&data_home);
    let server = spawn_hermetic(workspace.path());
    let server_origin = format!("http://127.0.0.1:{}", server.port());
    let host = mimux_infra::connections::read_host_credential(&data_home.join("mimux")).unwrap();
    let mut client = anonymous_client(server.port()).await;
    let grant = client
        .issue_pairing_credential(host_request(
            IssuePairingCredentialRequest {
                origin: server_origin.clone(),
                passcode: None,
            },
            &host,
        ))
        .await
        .unwrap()
        .into_inner();
    let mut pair = tonic::Request::new(PairDeviceRequest {
        credential: grant.credential,
        label: "Test phone".to_owned(),
        credential_in_response: true,
    });
    pair.metadata_mut()
        .insert("origin", server_origin.parse().unwrap());
    let paired = client.pair_device(pair).await.unwrap();
    assert!(
        paired.metadata().get("set-cookie").is_some(),
        "a page of this box's own origin keeps the cookie too"
    );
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
    let credential = paired.into_inner().device_credential;
    assert_eq!(cookie, format!("mimux_session={credential}"));

    let authenticate = |authorization: &str, cookie: Option<&str>| {
        let mut request = tonic::Request::new(GetConnectionAuthenticationRequest {});
        request
            .metadata_mut()
            .insert("authorization", authorization.parse().unwrap());
        if let Some(cookie) = cookie {
            request
                .metadata_mut()
                .insert("cookie", cookie.parse().unwrap());
        }
        request
            .metadata_mut()
            .insert("origin", server_origin.parse().unwrap());
        request
    };
    let stale = format!("Bearer {}", "0".repeat(64));
    assert!(
        client
            .get_connection_authentication(authenticate(&stale, Some(&cookie)))
            .await
            .unwrap()
            .into_inner()
            .authenticated,
        "the cookie admits a page whose bearer credential no longer works"
    );
    assert!(
        !client
            .get_connection_authentication(authenticate(&stale, None))
            .await
            .unwrap()
            .into_inner()
            .authenticated
    );
    assert!(
        client
            .get_connection_authentication(authenticate(&format!("Bearer {credential}"), None))
            .await
            .unwrap()
            .into_inner()
            .authenticated
    );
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
