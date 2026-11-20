//! Feed streams compressed across the stream for clients that ask, beside plain ones.

use futures_util::StreamExt as _;
use mimux_wire::{
    feed_fingerprint::FeedFingerprint,
    feed_frames::{FeedCompression, FeedFrameDecoder},
    pb,
};

use super::spawn_hermetic;
use crate::support;

async fn next_encoded_update(
    stream: &mut support::streaming::ClientStream,
    decoder: &mut FeedFrameDecoder,
) -> bytes::Bytes {
    let frame = tokio::time::timeout(std::time::Duration::from_secs(5), stream.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    decoder.decode_encoded(frame).unwrap()
}

async fn next_update(
    stream: &mut support::streaming::ClientStream,
    decoder: &mut FeedFrameDecoder,
) -> pb::WatchSystemSettingsResponse {
    prost::Message::decode(next_encoded_update(stream, decoder).await).unwrap()
}

#[tokio::test]
async fn a_feed_compresses_only_for_a_client_that_asks_and_carries_the_same_updates() {
    let workspace = tempfile::tempdir().unwrap();
    support::migrate_data_home(&workspace.path().join(".run/dev-state/data"));
    let server = spawn_hermetic(workspace.path());
    let bootstrap = support::stream_bootstrap(server.port()).await;
    assert_eq!(
        FeedCompression::offered(&bootstrap),
        FeedCompression::StreamDeflate
    );
    assert_eq!(
        bootstrap.wire_contract,
        mimux_wire::WIRE_CONTRACT,
        "a resumed page learns of a server update from the session it reopens"
    );
    let connection = support::stream_connection(server.port()).await;
    let watch =
        || pb::stream_open::Request::SystemSettings(pb::WatchSystemSettingsRequest::default());
    let mut plain = connection.open(watch()).await.unwrap();
    let mut plain_decoder = FeedFrameDecoder::new(FeedCompression::Off);
    let mut compressed = connection
        .open_with(watch(), FeedCompression::StreamDeflate)
        .await
        .unwrap();
    let mut compressed_decoder = FeedFrameDecoder::new(FeedCompression::StreamDeflate);

    let first = next_update(&mut plain, &mut plain_decoder).await;
    assert_eq!(
        next_update(&mut compressed, &mut compressed_decoder).await,
        first
    );

    pb::system_settings_service_client::SystemSettingsServiceClient::new(
        support::connect(server.port()).await,
    )
    .set_file_icon_theme(pb::SetFileIconThemeRequest {
        file_icon_theme: pb::FileIconTheme::Material.into(),
    })
    .await
    .unwrap();
    let changed = next_update(&mut plain, &mut plain_decoder).await;
    assert_ne!(changed, first);
    assert_eq!(
        next_update(&mut compressed, &mut compressed_decoder).await,
        changed,
        "the second compressed update decodes against the first one's history"
    );
}

#[tokio::test]
async fn a_compressed_feed_reopened_with_the_fingerprint_it_holds_answers_unchanged() {
    let workspace = tempfile::tempdir().unwrap();
    support::migrate_data_home(&workspace.path().join(".run/dev-state/data"));
    let server = spawn_hermetic(workspace.path());
    let connection = support::stream_connection(server.port()).await;
    let watch = |held_fingerprint| {
        pb::stream_open::Request::SystemSettings(pb::WatchSystemSettingsRequest {
            held_fingerprint,
        })
    };
    let mut plain = connection.open(watch(None)).await.unwrap();
    let plain_update =
        next_encoded_update(&mut plain, &mut FeedFrameDecoder::new(FeedCompression::Off)).await;
    let mut compressed = connection
        .open_with(watch(None), FeedCompression::StreamDeflate)
        .await
        .unwrap();
    let compressed_update = next_encoded_update(
        &mut compressed,
        &mut FeedFrameDecoder::new(FeedCompression::StreamDeflate),
    )
    .await;
    assert_eq!(compressed_update, plain_update);
    let held = FeedFingerprint::from_encoded(&compressed_update).to_wire();

    let mut reopened = connection
        .open_with(watch(Some(held)), FeedCompression::StreamDeflate)
        .await
        .unwrap();
    let answer = next_update(
        &mut reopened,
        &mut FeedFrameDecoder::new(FeedCompression::StreamDeflate),
    )
    .await;

    assert_eq!(
        answer,
        pb::WatchSystemSettingsResponse {
            unchanged: true,
            ..Default::default()
        }
    );
}
