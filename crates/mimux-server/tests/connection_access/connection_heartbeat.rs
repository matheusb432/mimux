//! The stream on which the server echoes a client's heartbeats, which its bootstrap offers.

use std::time::Duration;

use bytes::Bytes;
use futures_util::{SinkExt as _, StreamExt as _};
use mimux_wire::pb;
use prost::Message as _;

use super::spawn_hermetic;
use crate::support;

#[tokio::test]
async fn the_server_offers_heartbeats_and_echoes_each_on_its_stream_until_one_is_unreadable() {
    let workspace = tempfile::tempdir().unwrap();
    support::migrate_data_home(&workspace.path().join(".run/dev-state/data"));
    let server = spawn_hermetic(workspace.path());
    assert!(
        support::stream_bootstrap(server.port())
            .await
            .connection_heartbeat
    );
    let connection = support::stream_connection(server.port()).await;
    let mut heartbeats = connection
        .open(pb::stream_open::Request::ConnectionHeartbeat(
            pb::ConnectionHeartbeatRequest {},
        ))
        .await
        .unwrap();

    for nonce in [1, 2, u64::MAX] {
        heartbeats
            .send(Bytes::from(
                pb::ConnectionHeartbeat { nonce }.encode_to_vec(),
            ))
            .await
            .unwrap();
        let echo = tokio::time::timeout(
            Duration::from_secs(5),
            heartbeats.message::<pb::ConnectionHeartbeat>(),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(echo, Some(pb::ConnectionHeartbeat { nonce }));
    }

    heartbeats.send(Bytes::from_static(&[0xff])).await.unwrap();
    let ended = tokio::time::timeout(Duration::from_secs(5), heartbeats.next())
        .await
        .unwrap();
    assert!(
        !matches!(ended, Some(Ok(_))),
        "an unreadable heartbeat ends its stream, which answered {ended:?}"
    );
}
