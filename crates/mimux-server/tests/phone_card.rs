#![allow(clippy::unwrap_used, reason = "test setup and assertions")]

//! A hermetic server publishes no phone card.

use mimux_models::phone_card::PhoneCardState;
use mimux_wire::pb::{
    self, ErrorDetail, ErrorReason, phone_card_service_client::PhoneCardServiceClient,
};
use prost::Message as _;

use crate::support;

#[tokio::test]
async fn a_hermetic_server_hides_the_card_and_refuses_to_turn_it_on() {
    let root = tempfile::tempdir().unwrap();
    support::migrate_data_home(&root.path().join(".run/dev-state/data"));
    // A key file where a server that publishes would look for it, beside its configuration.
    let configuration = root.path().join("xdg-config/mimux");
    std::fs::create_dir_all(&configuration).unwrap();
    std::fs::write(configuration.join("pushward-api-key"), "hlk_unused").unwrap();
    let server = support::spawn_on_free_port(|port| {
        support::server_command(root.path(), &[])
            .args(["--hermetic", "--port", &port.to_string()])
            .args(support::WEBTRANSPORT_PORT_EPHEMERAL_ARGS)
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap()
    });
    let unconfigured = pb::PhoneCardState::from(PhoneCardState::Unconfigured);

    let mut stream = support::open_stream(
        server.port(),
        pb::stream_open::Request::PhoneCard(pb::WatchPhoneCardRequest {}),
    )
    .await;
    let update: pb::WatchPhoneCardResponse = stream.message().await.unwrap().unwrap();
    assert_eq!(update.state, Some(unconfigured));

    let mut phone_card = PhoneCardServiceClient::new(support::connect(server.port()).await);
    let read = phone_card
        .get_phone_card(pb::GetPhoneCardRequest {})
        .await
        .unwrap();
    assert_eq!(read.into_inner().state, Some(unconfigured));
    let refused = phone_card
        .turn_on_phone_card(pb::TurnOnPhoneCardRequest {})
        .await
        .unwrap_err();
    assert_eq!(
        ErrorDetail::decode(refused.details()).unwrap().reason(),
        ErrorReason::PhoneCardUnconfigured
    );
}
