//! Host listings: when hosts are scanned, retries of dormant hosts, the shared host stream, and
//! mutations that wait for listings in flight.

use std::time::{Duration, Instant};

use mimux_wire::pb::{
    self, CreateProjectTerminalSessionsRequest, project_service_client::ProjectServiceClient,
    terminal_session_service_client::TerminalSessionServiceClient,
};

use super::{FAKE_SSH, RemoteFixture, next_tabs, remote_fixture, remote_fixture_with_connection};
use crate::support;

/// Waits for a listing `accepts`. The bound outlasts a requested listing, and the shortened
/// background listing of a host that failed twice, which a dormant host waits for, with room for
/// a loaded machine.
async fn remote_host_where(
    stream: &mut support::streaming::ClientStream,
    accepts: impl Fn(&pb::RemoteHostSessions) -> bool,
) -> pb::RemoteHostSessions {
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let response = stream
                .message::<pb::WatchRemoteHostsResponse>()
                .await
                .unwrap()
                .unwrap();
            assert_eq!(response.remote_hosts.len(), 1);
            let host = response.remote_hosts.into_iter().next().unwrap();
            assert_eq!(host.host, "notebook");
            if accepts(&host) {
                return host;
            }
        }
    })
    .await
    .unwrap()
}

fn scan_count(fixture: &RemoteFixture) -> usize {
    std::fs::read_to_string(fixture.sessions.with_extension("scans"))
        .unwrap_or_default()
        .lines()
        .count()
}

fn login_count(fixture: &RemoteFixture) -> usize {
    std::fs::read_to_string(fixture.sessions.with_extension("logins"))
        .unwrap_or_default()
        .lines()
        .count()
}

async fn wait_for_scan_count(fixture: &RemoteFixture, count: usize) {
    let counted = tokio::time::timeout(Duration::from_secs(5), async {
        while scan_count(fixture) < count {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    assert!(
        counted.is_ok(),
        "the host was listed {} times, not {count}",
        scan_count(fixture)
    );
}

// The catalog reads the saved listing. Listing sessions would request another scan.
async fn last_answered(fixture: &RemoteFixture) -> i64 {
    TerminalSessionServiceClient::new(fixture.channel.clone())
        .get_terminal_catalog(pb::GetTerminalCatalogRequest {
            profile_id: fixture.profile_id,
        })
        .await
        .unwrap()
        .into_inner()
        .remote_hosts[0]
        .connection
        .as_ref()
        .unwrap()
        .last_seen_unix_millis
        .unwrap()
}

#[tokio::test]
async fn hosts_are_listed_once_a_minute_until_a_client_follows_them_or_asks() {
    let timers = support::RemoteHostTimerDivisor(20);
    let fixture = remote_fixture_with_connection(&["alpha"], false, timers).await;
    wait_for_scan_count(&fixture, 1).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(
        scan_count(&fixture),
        1,
        "a host nobody follows is listed as the server starts, then once a minute"
    );
    let first = last_answered(&fixture).await;
    wait_for_scan_count(&fixture, 2).await;
    let background_scan = Instant::now();
    let updated = tokio::time::timeout(Duration::from_secs(5), async {
        while last_answered(&fixture).await <= first {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    assert!(
        updated.is_ok(),
        "the background listing left the last answer stale"
    );

    TerminalSessionServiceClient::new(fixture.channel.clone())
        .refresh_remote_hosts(pb::RefreshRemoteHostsRequest {})
        .await
        .unwrap();
    wait_for_scan_count(&fixture, 3).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(scan_count(&fixture), 3, "a request lists the host once");

    std::fs::write(&fixture.sessions, "alpha\nalpha-1\n").unwrap();
    let mut hosts = support::open_stream(
        fixture.server.port(),
        pb::stream_open::Request::RemoteHosts(pb::WatchRemoteHostsRequest {
            held_fingerprint: None,
        }),
    )
    .await;
    remote_host_where(&mut hosts, |host| {
        matches!(
            &host.listing,
            Some(pb::remote_host_sessions::Listing::Running(running))
                if running.session_names == ["alpha", "alpha-1"]
        )
    })
    .await;
    assert_eq!(scan_count(&fixture), 4, "a follower lists the host at once");
    assert!(
        background_scan.elapsed() < timers.divide(Duration::from_mins(1)),
        "the refresh and follower should both list the host before its next background scan"
    );
}

#[tokio::test]
async fn a_host_whose_mimux_repeats_its_listing_is_listed_again_without_a_new_login() {
    let fixture =
        remote_fixture_with_connection(&["alpha"], false, support::RemoteHostTimerDivisor(10))
            .await;
    wait_for_scan_count(&fixture, 1).await;
    std::fs::write(fixture.sessions.with_extension("repeats"), "").unwrap();
    std::fs::write(&fixture.sessions, "alpha\nalpha-1\n").unwrap();
    fixture.wait_for_listing(&["alpha", "alpha-1"]).await;
    let (logins, scans) = (login_count(&fixture), scan_count(&fixture));

    for sessions in [&["alpha"][..], &["alpha", "alpha-2"], &["alpha-2"]] {
        std::fs::write(&fixture.sessions, sessions.join("\n") + "\n").unwrap();
        fixture.wait_for_listing(sessions).await;
    }
    assert!(scan_count(&fixture) >= scans + 3);
    assert_eq!(
        login_count(&fixture),
        logins,
        "listings after the first ask the command the host keeps running"
    );
}

#[tokio::test]
async fn dormant_hosts_recover_on_the_background_retry() {
    let fixture =
        remote_fixture_with_connection(&["alpha"], true, support::RemoteHostTimerDivisor(10)).await;
    let mut hosts = support::open_stream(
        fixture.server.port(),
        pb::stream_open::Request::RemoteHosts(pb::WatchRemoteHostsRequest {
            held_fingerprint: None,
        }),
    )
    .await;
    let dormant = remote_host_where(&mut hosts, |host| {
        matches!(
            host.listing,
            Some(pb::remote_host_sessions::Listing::Unreachable(_))
        )
    })
    .await;
    assert_eq!(
        dormant.connection,
        Some(pb::RemoteHostConnection::default())
    );
    assert_eq!(dormant.last_known_session_names, Vec::<String>::new());

    let offline = fixture.sessions.with_extension("offline");
    std::fs::write(&offline, "host still unreachable\n").unwrap();
    TerminalSessionServiceClient::new(fixture.channel.clone())
        .refresh_remote_hosts(pb::RefreshRemoteHostsRequest {})
        .await
        .unwrap();
    let retried = remote_host_where(&mut hosts, |host| {
        matches!(&host.listing, Some(pb::remote_host_sessions::Listing::Unreachable(reason)) if reason.contains("still unreachable"))
    })
    .await;
    assert_eq!(retried.connection, dormant.connection);

    std::fs::remove_file(&offline).unwrap();
    let initial = remote_host_where(&mut hosts, |host| {
        matches!(
            host.listing,
            Some(pb::remote_host_sessions::Listing::Running(_))
        )
    })
    .await;
    assert_eq!(
        initial.listing,
        Some(pb::remote_host_sessions::Listing::Running(
            pb::RemoteSessionNames {
                session_names: vec!["alpha".to_owned()],
            }
        ))
    );
    let connection = initial.connection.unwrap();
    assert!(connection.last_seen_unix_millis.is_some());
    assert_eq!(connection.disconnected_since_unix_millis, None);
}

#[tokio::test]
async fn remote_host_stream_shares_listings_mutations_and_last_known_sessions() {
    let fixture = remote_fixture(&["alpha"]).await;
    fixture.wait_for_listing(&["alpha"]).await;
    let mut hosts = support::open_stream(
        fixture.server.port(),
        pb::stream_open::Request::RemoteHosts(pb::WatchRemoteHostsRequest {
            held_fingerprint: None,
        }),
    )
    .await;
    ProjectServiceClient::new(fixture.channel.clone())
        .create_project_terminal_sessions(CreateProjectTerminalSessionsRequest {
            project_id: "ALP".to_owned(),
            session_names: vec!["alpha-1".to_owned()],
            host: Some("notebook".to_owned()),
        })
        .await
        .unwrap();
    let created = remote_host_where(&mut hosts, |host| {
        matches!(&host.listing, Some(pb::remote_host_sessions::Listing::Running(running)) if running.session_names == ["alpha", "alpha-1"])
    })
    .await;
    assert_eq!(
        created.listing,
        Some(pb::remote_host_sessions::Listing::Running(
            pb::RemoteSessionNames {
                session_names: vec!["alpha".to_owned(), "alpha-1".to_owned()],
            }
        ))
    );
    fixture.open_tab(Some("notebook"), "alpha-1").await.unwrap();

    let offline = fixture.sessions.with_extension("offline");
    std::fs::write(&offline, "host unreachable\n").unwrap();
    TerminalSessionServiceClient::new(fixture.channel.clone())
        .refresh_remote_hosts(pb::RefreshRemoteHostsRequest {})
        .await
        .unwrap();
    let unreachable = remote_host_where(&mut hosts, |host| {
        matches!(
            host.listing,
            Some(pb::remote_host_sessions::Listing::Unreachable(_))
        )
    })
    .await;
    assert_eq!(unreachable.last_known_session_names, ["alpha", "alpha-1"]);
    let outage = unreachable.connection.as_ref().unwrap();
    assert!(outage.last_seen_unix_millis.is_some());
    assert!(outage.disconnected_since_unix_millis >= outage.last_seen_unix_millis);
    let catalog = TerminalSessionServiceClient::new(fixture.channel.clone())
        .get_terminal_catalog(pb::GetTerminalCatalogRequest {
            profile_id: fixture.profile_id,
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(
        catalog.remote_hosts.as_slice(),
        std::slice::from_ref(&unreachable)
    );
    assert!(catalog.sessions.iter().any(|row| {
        row.session.as_ref().is_some_and(|session| {
            session.host.as_deref() == Some("notebook") && session.session_name == "alpha-1"
        }) && row.live
    }));
    let mut tabs = fixture.watch_tabs().await;
    assert_eq!(next_tabs(&mut tabs).await, ["notebook: alpha-1"]);

    std::fs::write(&offline, "host still unreachable\n").unwrap();
    TerminalSessionServiceClient::new(fixture.channel.clone())
        .refresh_remote_hosts(pb::RefreshRemoteHostsRequest {})
        .await
        .unwrap();
    let retried = remote_host_where(&mut hosts, |host| {
        matches!(&host.listing, Some(pb::remote_host_sessions::Listing::Unreachable(reason)) if reason.contains("still unreachable"))
    })
    .await;
    assert_eq!(retried.connection, unreachable.connection);

    std::fs::remove_file(offline).unwrap();
    std::fs::write(&fixture.sessions, "alpha-2\n").unwrap();
    TerminalSessionServiceClient::new(fixture.channel.clone())
        .refresh_remote_hosts(pb::RefreshRemoteHostsRequest {})
        .await
        .unwrap();
    let recovered = remote_host_where(&mut hosts, |host| {
        matches!(&host.listing, Some(pb::remote_host_sessions::Listing::Running(running)) if running.session_names == ["alpha-2"])
    })
    .await;
    assert_eq!(
        recovered.listing,
        Some(pb::remote_host_sessions::Listing::Running(
            pb::RemoteSessionNames {
                session_names: vec!["alpha-2".to_owned()],
            }
        ))
    );
    assert_eq!(recovered.last_known_session_names, Vec::<String>::new());
    let connection = recovered.connection.unwrap();
    assert!(connection.last_seen_unix_millis >= outage.last_seen_unix_millis);
    assert_eq!(connection.disconnected_since_unix_millis, None);
    let mut tabs = fixture.watch_tabs().await;
    assert_eq!(next_tabs(&mut tabs).await, ["notebook: alpha-1"]);
}

#[tokio::test]
async fn remote_session_mutations_wait_for_in_flight_listings() {
    #[derive(Clone, Copy, Debug)]
    enum Mutation {
        Ensure,
        Create,
        Delete,
    }

    let fixture = remote_fixture(&["alpha"]).await;
    fixture.wait_for_listing(&["alpha"]).await;
    fixture.open_tab(None, "alpha").await.unwrap();
    let delayed = FAKE_SSH.replace(
        r#"    listed="$state"
"#,
        r#"    listed="$state"
    if mv "$state.listing-armed" "$state.listing-claimed" 2>/dev/null; then
      cp "$state" "$state.listing-snapshot"
      listed="$state.listing-snapshot"
      : > "$state.listing-started"
      attempts=0
      while ! test -f "$state.listing-release"; do
        attempts=$((attempts + 1))
        [ "$attempts" -lt 200 ] || exit 1
        sleep 0.05
      done
    fi
"#,
    );
    assert_ne!(delayed, FAKE_SSH);
    std::fs::write(fixture.sessions.with_file_name("ssh"), delayed).unwrap();

    for (operation, expected) in [
        (Mutation::Ensure, vec!["alpha", "alpha-1"]),
        (Mutation::Create, vec!["alpha", "alpha-1", "alpha-2"]),
        (Mutation::Delete, vec!["alpha", "alpha-2"]),
    ] {
        let release = hold_next_listing(&fixture).await;
        let mutation = async {
            let mut terminal = TerminalSessionServiceClient::new(fixture.channel.clone());
            match operation {
                Mutation::Ensure => terminal
                    .ensure_terminal_session(pb::EnsureTerminalSessionRequest {
                        session_name: "alpha-1".to_owned(),
                        host: Some("notebook".to_owned()),
                    })
                    .await
                    .map(|_| ()),
                Mutation::Create => ProjectServiceClient::new(fixture.channel.clone())
                    .create_project_terminal_sessions(CreateProjectTerminalSessionsRequest {
                        project_id: "ALP".to_owned(),
                        session_names: vec!["alpha-2".to_owned()],
                        host: Some("notebook".to_owned()),
                    })
                    .await
                    .map(|_| ()),
                Mutation::Delete => terminal
                    .delete_terminal_session(pb::DeleteTerminalSessionRequest {
                        session_name: "alpha-1".to_owned(),
                        host: Some("notebook".to_owned()),
                    })
                    .await
                    .map(|_| ()),
            }
        };
        tokio::pin!(mutation);
        let completed = tokio::time::timeout(Duration::from_millis(250), &mut mutation).await;
        std::fs::write(release, "").unwrap();
        assert!(
            completed.is_err(),
            "{operation:?} overtook an older listing"
        );
        tokio::time::timeout(Duration::from_secs(10), &mut mutation)
            .await
            .unwrap()
            .unwrap();
        match operation {
            Mutation::Ensure => fixture.open_tab(Some("notebook"), "alpha-1").await.unwrap(),
            Mutation::Create => fixture.open_tab(Some("notebook"), "alpha-2").await.unwrap(),
            Mutation::Delete => {}
        }
        assert_eq!(fixture.listed_sessions().await.unwrap(), expected);
        let mut tabs = fixture.watch_tabs().await;
        assert_eq!(
            next_tabs(&mut tabs).await,
            std::iter::once("alpha".to_owned())
                .chain(
                    expected
                        .iter()
                        .skip(1)
                        .map(|name| format!("notebook: {name}"))
                )
                .collect::<Vec<_>>()
        );
    }
}

async fn hold_next_listing(fixture: &RemoteFixture) -> std::path::PathBuf {
    let started = fixture.sessions.with_extension("listing-started");
    let release = fixture.sessions.with_extension("listing-release");
    for path in [&started, &release] {
        if path.exists() {
            std::fs::remove_file(path).unwrap();
        }
    }
    std::fs::write(fixture.sessions.with_extension("listing-armed"), "").unwrap();
    TerminalSessionServiceClient::new(fixture.channel.clone())
        .refresh_remote_hosts(pb::RefreshRemoteHostsRequest {})
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        while !started.exists() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    release
}
