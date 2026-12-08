#![cfg(test)]
#![allow(clippy::unwrap_used, reason = "test setup and assertions")]

//! Reading the wake relay's certificate list over HTTP: a list is read, and an error answer, a
//! redirect, or a list past the size cap is refused.

use std::net::{Ipv4Addr, SocketAddrV4};

use mimux_infra::connections::wake_relay_certificates::{
    WakeRelayCertificateSource, WakeRelayCertificatesError,
};
use mimux_models::{
    connections::wake_relay::{
        CertificateSha256, WakeRelayAddress, WakeRelayCertificate, WakeRelayCertificates,
    },
    phone_relay::PhoneRelayCertificates,
};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

/// The reader's cap, which a padded list passes by one byte.
const RESPONSE_BYTES_MAX: usize = 64 * 1024;

/// Starts a relay that answers every request with `status` and `body`, and a `Location` that a
/// redirect would follow.
async fn relay_answering(status: &'static str, body: Vec<u8>) -> WakeRelayAddress {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut connection, _)) = listener.accept().await {
            let mut request = [0; 4096];
            let _ = connection.read(&mut request).await;
            let head = format!(
                "HTTP/1.1 {status}\r\nlocation: http://127.0.0.1:{port}/certificates\r\n\
                 content-type: application/json\r\ncontent-length: {}\r\n\
                 connection: close\r\n\r\n",
                body.len()
            );
            let _ = connection.write_all(head.as_bytes()).await;
            let _ = connection.write_all(&body).await;
        }
    });
    WakeRelayAddress::parse(&format!("http://127.0.0.1:{port}")).unwrap()
}

fn certificate_list() -> PhoneRelayCertificates {
    let now = jiff::Timestamp::from_second(jiff::Timestamp::now().as_second()).unwrap();
    let certificate = WakeRelayCertificate::try_new(
        CertificateSha256::new([1; 32]),
        now - jiff::SignedDuration::from_hours(24),
        now + jiff::SignedDuration::from_hours(24),
    )
    .unwrap();
    PhoneRelayCertificates {
        listen: SocketAddrV4::new(Ipv4Addr::new(192, 0, 2, 7), 7980),
        certificates: WakeRelayCertificates::try_new(vec![certificate]).unwrap(),
    }
}

#[tokio::test]
async fn the_reader_takes_a_list_and_refuses_errors_redirects_and_lists_past_its_cap() {
    let list = certificate_list();
    let json = mimux_wire::phone_relay::phone_relay_certificates_to_json(&list).unwrap();
    let mut padded = json.clone();
    padded.resize(RESPONSE_BYTES_MAX + 1, b' ');
    let source = WakeRelayCertificateSource::new().unwrap();

    let read = source.fetch(&relay_answering("200 OK", json).await).await;
    let failed = source
        .fetch(&relay_answering("500 Internal Server Error", Vec::new()).await)
        .await;
    let redirected = source
        .fetch(&relay_answering("302 Found", Vec::new()).await)
        .await;
    let oversized = source.fetch(&relay_answering("200 OK", padded).await).await;

    assert_eq!(read.unwrap(), list);
    assert!(
        matches!(failed, Err(WakeRelayCertificatesError::Status(status)) if status.as_u16() == 500),
        "{failed:?}"
    );
    assert!(
        matches!(redirected, Err(WakeRelayCertificatesError::Status(status)) if status.as_u16() == 302),
        "{redirected:?}"
    );
    assert!(
        matches!(oversized, Err(WakeRelayCertificatesError::TooLarge)),
        "{oversized:?}"
    );
}
