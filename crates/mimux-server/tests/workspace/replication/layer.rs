//! The replica layer between two boxes: a peer that streams another format waits until both run
//! one build, and a peer's presence lists show only while its stream lasts, as do the hosts it
//! says it can wake on its listing.

use super::*;

/// How `tower` replicates `gus` once `settled` holds for it, or as it stood at the deadline.
async fn gus_seen_by(
    tower: &Peer,
    settled: impl Fn(&pb::WorkspacePeerReplication) -> bool,
) -> pb::WorkspacePeerReplication {
    let deadline = Instant::now() + STREAM_WAIT_MAX;
    loop {
        let peer = tower
            .replication()
            .await
            .peers
            .into_iter()
            .find(|peer| peer.machine == "gus")
            .unwrap();
        if settled(&peer) || Instant::now() > deadline {
            return peer;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

#[tokio::test]
async fn a_peer_streaming_another_format_waits_unapplied_until_both_run_one_build() {
    let relay = Relay::start().await;
    let (tower, gus) = peers(&relay).await;
    relay.announce_format("gus", Some(1));
    tower.sync().await;
    let unsupported = gus_seen_by(&tower, |peer| {
        matches!(
            peer.state,
            Some(pb::workspace_peer_replication::State::Unsupported(_))
        )
    })
    .await;
    assert!(
        matches!(
            &unsupported.state,
            Some(pb::workspace_peer_replication::State::Unsupported(reason))
                if reason.contains("format 1")
        ),
        "{unsupported:?}"
    );
    let theme_before: String = tower.scalar(FILE_ICON_THEME).await;
    set_file_icon_theme(&gus, pb::FileIconTheme::CatppuccinLatte).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(
        tower.scalar::<String>(FILE_ICON_THEME).await,
        theme_before,
        "a stream in another format applies nothing"
    );

    relay.announce_format("gus", None);
    tower.sync().await;
    let latte = "catppuccin_latte".to_owned();
    assert_eq!(tower.wait_for(FILE_ICON_THEME, &latte).await, latte);
}

#[tokio::test]
async fn a_peers_presence_lists_show_while_its_stream_lasts() {
    let relay = Relay::start().await;
    let (tower, _gus) = peers(&relay).await;
    relay.add_presence(
        "gus",
        vec![pb::WorkspacePresence {
            module: "tasks".to_owned(),
            entries: vec![b"MUX-0489".to_vec(), b"MUX-0492".to_vec()],
            acknowledgement: None,
        }],
    );
    tower.sync().await;
    let present = gus_seen_by(&tower, |peer| !peer.presence.is_empty()).await;
    assert_eq!(
        present
            .presence
            .iter()
            .map(|list| (list.module.as_str(), list.entries.len()))
            .collect::<Vec<_>>(),
        [("tasks", 2)]
    );

    relay.cut("gus");
    tower.sync().await;
    let lapsed = gus_seen_by(&tower, |peer| peer.presence.is_empty()).await;
    assert!(lapsed.presence.is_empty(), "{lapsed:?}");
    let stored: i64 = tower
        .scalar("SELECT count(*) FROM replica_record WHERE kind NOT GLOB 'core.*'")
        .await;
    assert_eq!(stored, 0, "presence is never stored");
}

/// The hosts `tower` lists `gus` as able to wake, once `settled` holds for them, or as they
/// stood at the deadline.
async fn gus_wakeable_hosts_seen_by(
    tower: &Peer,
    settled: impl Fn(&[String]) -> bool,
) -> Vec<String> {
    let deadline = Instant::now() + STREAM_WAIT_MAX;
    loop {
        let wakeable = pb::terminal_session_service_client::TerminalSessionServiceClient::new(
            tower.channel().await,
        )
        .list_terminal_sessions(pb::ListTerminalSessionsRequest {})
        .await
        .unwrap()
        .into_inner()
        .remote_hosts
        .into_iter()
        .find(|listed| listed.host == "gus")
        .unwrap()
        .wakeable_hosts;
        if settled(&wakeable) || Instant::now() > deadline {
            return wakeable;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

#[tokio::test]
async fn a_peers_listing_names_the_hosts_it_says_it_can_wake_while_its_stream_lasts() {
    let relay = Relay::start().await;
    let (tower, _gus) = peers(&relay).await;
    let nas = mimux_models::RemoteHost::try_new("nas".to_owned()).unwrap();
    let wakeable = mimux_wire::host_wake::host_wake_presence(&[nas]).unwrap();
    relay.add_presence("gus", vec![(&wakeable).into()]);
    tower.sync().await;
    assert_eq!(
        gus_wakeable_hosts_seen_by(&tower, |hosts| !hosts.is_empty()).await,
        ["nas"]
    );

    relay.cut("gus");
    tower.sync().await;
    assert_eq!(
        gus_wakeable_hosts_seen_by(&tower, <[String]>::is_empty).await,
        Vec::<String>::new(),
        "a host it no longer hears from wakes nothing for it"
    );
}

#[tokio::test]
async fn the_stream_of_a_peer_that_announced_it_goes_down_ends_though_the_peer_leaves_it_open() {
    let relay = Relay::start().await;
    let (tower, _gus) = peers(&relay).await;
    let down =
        mimux_wire::host_power::power_presence(mimux_wire::host_power::HostPowerAnnouncement {
            kind: mimux_models::RemoteHostPowerChangeKind::Down(
                mimux_models::RemoteHostPowerDown::Sleep(mimux_models::RemoteHostSleepReason::Idle),
            ),
            sent_at_unix_millis: 0,
        })
        .unwrap();
    relay.add_presence("gus", vec![(&down).into()]);
    tower.sync().await;
    let announced = gus_seen_by(&tower, |peer| !peer.presence.is_empty()).await;
    assert_eq!(announced.presence.len(), 1, "{announced:?}");

    let ended = gus_seen_by(&tower, |peer| {
        matches!(
            peer.state,
            Some(pb::workspace_peer_replication::State::Unreachable(_))
        )
    })
    .await;
    assert!(
        ended.presence.is_empty()
            && matches!(
                ended.state,
                Some(pb::workspace_peer_replication::State::Unreachable(_))
            ),
        "{ended:?}"
    );
}
