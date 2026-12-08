#![cfg(test)]
#![cfg(all(not(target_arch = "wasm32"), feature = "native-streaming"))]

use std::time::Duration;

use bytes::Bytes;
use futures_util::{SinkExt as _, StreamExt as _};
use mimux_client::streaming::StreamConnection;
use mimux_wire::{
    pb,
    streaming::{FRAME_BYTES_MAX, codec::FrameCodec},
};
use wtransport::{Endpoint, Identity, ServerConfig, endpoint::endpoint_side::Server};

fn server() -> (Endpoint<Server>, pb::OpenStreamConnectionResponse) {
    let identity = Identity::self_signed(["localhost", "127.0.0.1"]).unwrap();
    let certificate_hashes = vec![
        identity.certificate_chain().as_slice()[0]
            .hash()
            .as_ref()
            .to_vec(),
    ];
    let endpoint = Endpoint::server(
        ServerConfig::builder()
            .with_bind_address("127.0.0.1:0".parse().unwrap())
            .with_identity(identity)
            .build(),
    )
    .unwrap();
    let bootstrap = pb::OpenStreamConnectionResponse {
        url: format!("https://{}/streams", endpoint.local_addr().unwrap()),
        certificate_hashes,
        feed_compression: false,
        wire_contract: mimux_wire::WIRE_CONTRACT.to_owned(),
        connection_heartbeat: false,
    };
    (endpoint, bootstrap)
}

#[tokio::test]
async fn the_last_stream_closes_the_connection_without_waiting_for_idle_timeout() {
    tokio::time::timeout(Duration::from_secs(3), async {
        let (server, bootstrap) = server();
        let (client, peer) = tokio::join!(
            StreamConnection::connect(bootstrap, "http://localhost"),
            async { server.accept().await.await.unwrap().accept().await.unwrap() },
        );
        let client = client.unwrap();
        let mut stream = client
            .open(pb::stream_open::Request::Activity(true))
            .await
            .unwrap();
        drop(client);

        let (send, receive) = peer.accept_bi().await.unwrap();
        let mut peer_stream = tokio_util::codec::Framed::new(
            tokio::io::join(receive, send),
            FrameCodec::new(FRAME_BYTES_MAX),
        );
        assert!(peer_stream.next().await.unwrap().is_ok());
        let reply = Bytes::from_static(b"still attached");
        peer_stream.send(reply.clone()).await.unwrap();
        assert_eq!(stream.next().await.unwrap().unwrap(), reply);

        drop(stream);
        assert!(matches!(
            peer.closed().await,
            wtransport::error::ConnectionError::ApplicationClosed(_)
        ));
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn close_notifies_the_peer_before_the_client_runtime_exits() {
    let (server, bootstrap) = server();
    let client = tokio::task::spawn_blocking(move || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let client = StreamConnection::connect(bootstrap, "http://localhost")
                    .await
                    .unwrap();
                client.close().await;
            });
    });
    tokio::time::timeout(Duration::from_secs(3), async {
        let peer = server.accept().await.await.unwrap().accept().await.unwrap();
        assert!(matches!(
            peer.closed().await,
            wtransport::error::ConnectionError::ApplicationClosed(_)
        ));
        client.await.unwrap();
    })
    .await
    .unwrap();
}
