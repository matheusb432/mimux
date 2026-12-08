//! What paired browsers report about their connections: kept once per event across restarts,
//! listed newest first a page at a time, and pruned by age and count as reports arrive.

use std::time::Duration;

use mimux_application::connections::record_client_events::{self, RecordClientEvents};
use mimux_models::connections::client_event::{
    CLIENT_EVENT_RETENTION, CLIENT_EVENTS_STORED_MAX, ClientEvent, ClientEventKey, ClientEventKind,
    ClientEventReport, ClientEventText, ClientEventTime, PageVisibility, SessionClose,
};
use mimux_wire::pb;

use super::{anonymous_client, host_request, restart_hermetic, spawn_hermetic};
use crate::support;

fn event(key: u64, occurred_at_unix_ms: i64, kind: ClientEventKind) -> ClientEvent {
    ClientEvent {
        key: ClientEventKey::new(key),
        occurred_at: ClientEventTime::from_unix_millis(occurred_at_unix_ms),
        page: PageVisibility::Visible,
        gateway: Some(mimux_models::MachineName::try_new("tower".to_owned()).unwrap()),
        kind,
    }
}

fn lost_session() -> ClientEventKind {
    ClientEventKind::SessionClosed {
        lifetime: Duration::from_secs(95),
        close: SessionClose::Lost {
            message: ClientEventText::cut("Connection lost."),
        },
    }
}

fn report(events: &[ClientEvent]) -> pb::ReportClientEventsRequest {
    pb::ReportClientEventsRequest {
        events: events.iter().map(pb::ClientEvent::from).collect(),
    }
}

/// Pairs a browser labelled `label` and returns its device ID and bearer credential.
async fn pair_browser(
    port: u16,
    host: &mimux_models::connections::ConnectionCredential,
    label: &str,
) -> (String, String) {
    let origin = format!("http://127.0.0.1:{port}");
    let mut client = anonymous_client(port).await;
    let grant = client
        .issue_pairing_credential(host_request(
            pb::IssuePairingCredentialRequest {
                origin: origin.clone(),
                passcode: None,
            },
            host,
        ))
        .await
        .unwrap()
        .into_inner();
    let mut pair = tonic::Request::new(pb::PairDeviceRequest {
        credential: grant.credential,
        label: label.to_owned(),
        credential_in_response: true,
    });
    pair.metadata_mut()
        .insert("origin", origin.parse().unwrap());
    let paired = client.pair_device(pair).await.unwrap().into_inner();
    (paired.device_id, paired.device_credential)
}

fn device_request<T>(message: T, port: u16, credential: &str) -> tonic::Request<T> {
    let mut request = tonic::Request::new(message);
    request.metadata_mut().insert(
        "authorization",
        format!("Bearer {credential}").parse().unwrap(),
    );
    request.metadata_mut().insert(
        "origin",
        format!("http://127.0.0.1:{port}").parse().unwrap(),
    );
    request
}

fn listing(page_size: u32) -> pb::ListClientEventsRequest {
    pb::ListClientEventsRequest {
        page_size,
        ..pb::ListClientEventsRequest::default()
    }
}

#[tokio::test]
async fn a_browsers_events_are_kept_once_across_a_restart_and_listed_newest_first() {
    let workspace = tempfile::tempdir().unwrap();
    let data_home = workspace.path().join(".run/dev-state/data");
    support::migrate_data_home(&data_home);
    let server = spawn_hermetic(workspace.path());
    let host = mimux_infra::connections::read_host_credential(&data_home.join("mimux")).unwrap();
    let (device_id, credential) = pair_browser(server.port(), &host, "Test phone").await;
    let events = [
        event(1, 1_000, ClientEventKind::PageHidden),
        event(2, 3_000, lost_session()),
        event(
            3,
            2_000,
            ClientEventKind::PageShown {
                hidden_for: Duration::from_secs(1),
            },
        ),
    ];
    let mut client = anonymous_client(server.port()).await;
    for _ in 0..2 {
        client
            .report_client_events(device_request(report(&events), server.port(), &credential))
            .await
            .unwrap();
    }

    let server = restart_hermetic(server, workspace.path());
    let mut client = anonymous_client(server.port()).await;
    let first = client
        .list_client_events(host_request(listing(2), &host))
        .await
        .unwrap()
        .into_inner();
    let keys = |page: &pb::ListClientEventsResponse| {
        page.events
            .iter()
            .map(|stored| stored.event.as_ref().unwrap().key)
            .collect::<Vec<_>>()
    };
    assert_eq!(keys(&first), [2, 3], "newest first, each once");
    assert_eq!(
        first.events[0].device_id.as_deref(),
        Some(device_id.as_str())
    );
    assert_eq!(first.events[0].device_label.as_deref(), Some("Test phone"));
    assert_eq!(
        ClientEvent::try_from(first.events[0].event.clone().unwrap()).unwrap(),
        events[1]
    );
    assert_ne!(first.next_page_token, "");
    let second = client
        .list_client_events(host_request(
            pb::ListClientEventsRequest {
                page_token: Some(first.next_page_token.clone()),
                ..listing(2)
            },
            &host,
        ))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(keys(&second), [1]);
    assert_eq!(second.next_page_token, "");

    let since = client
        .list_client_events(host_request(
            pb::ListClientEventsRequest {
                since_unix_ms: Some(2_000),
                ..listing(0)
            },
            &host,
        ))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(keys(&since), [2, 3]);
    let other_device = client
        .list_client_events(host_request(
            pb::ListClientEventsRequest {
                device_id: Some("0".repeat(32)),
                ..listing(0)
            },
            &host,
        ))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(other_device.events.len(), 0);
    let own_device = client
        .list_client_events(device_request(
            pb::ListClientEventsRequest {
                device_id: Some(device_id.clone()),
                ..listing(0)
            },
            server.port(),
            &credential,
        ))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(keys(&own_device), [2, 3, 1]);
}

#[tokio::test]
async fn reports_without_events_or_with_an_unreadable_one_and_strange_listings_are_refused() {
    let workspace = tempfile::tempdir().unwrap();
    let data_home = workspace.path().join(".run/dev-state/data");
    support::migrate_data_home(&data_home);
    let server = spawn_hermetic(workspace.path());
    let host = mimux_infra::connections::read_host_credential(&data_home.join("mimux")).unwrap();
    let mut client = anonymous_client(server.port()).await;
    let unreadable = pb::ClientEvent {
        kind: None,
        ..pb::ClientEvent::from(&event(1, 1, ClientEventKind::PageHidden))
    };
    for request in [
        pb::ReportClientEventsRequest { events: Vec::new() },
        pb::ReportClientEventsRequest {
            events: vec![unreadable],
        },
    ] {
        let error = client
            .report_client_events(host_request(request, &host))
            .await
            .unwrap_err();
        assert_eq!(error.code(), tonic::Code::InvalidArgument, "{error:?}");
    }
    let error = client
        .report_client_events(report(&[event(1, 1, ClientEventKind::PageHidden)]))
        .await
        .unwrap_err();
    assert_eq!(error.code(), tonic::Code::Unauthenticated);
    for request in [
        listing(501),
        pb::ListClientEventsRequest {
            page_token: Some("someone else's".to_owned()),
            ..listing(0)
        },
        pb::ListClientEventsRequest {
            device_id: Some("phone".to_owned()),
            ..listing(0)
        },
    ] {
        let error = client
            .list_client_events(host_request(request, &host))
            .await
            .unwrap_err();
        assert_eq!(error.code(), tonic::Code::InvalidArgument, "{error:?}");
    }
}

async fn migrated_pool(directory: &std::path::Path) -> sqlx::SqlitePool {
    let database_path = mimux_infra::db::database_path_in(directory);
    let migration_pool = mimux_infra::db::build_migration_pool(&database_path)
        .await
        .unwrap();
    mimux_infra::db::migrate_database(&database_path, &migration_pool)
        .await
        .unwrap();
    migration_pool.close().await;
    mimux_infra::db::build_runtime_pool(&database_path)
        .await
        .unwrap()
}

async fn record(pool: &sqlx::SqlitePool, key: u64, received_at: ClientEventTime) -> u64 {
    record_client_events::execute(
        RecordClientEvents {
            device: None,
            report: ClientEventReport::try_new(vec![event(key, 1, ClientEventKind::PageHidden)])
                .unwrap(),
            received_at,
        },
        pool,
    )
    .await
    .unwrap()
}

async fn kept_keys(pool: &sqlx::SqlitePool) -> Vec<i64> {
    sqlx::query_scalar("SELECT event_key FROM client_event ORDER BY client_event_id")
        .fetch_all(pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn events_go_once_older_than_the_retention_or_beyond_the_count_kept() {
    let directory = tempfile::tempdir().unwrap();
    let pool = migrated_pool(directory.path()).await;
    let now = ClientEventTime::from_unix_millis(40 * 24 * 3_600 * 1_000);
    let past_retention = now.saturating_sub(CLIENT_EVENT_RETENTION + Duration::from_secs(1));
    let within_retention =
        now.saturating_sub(CLIENT_EVENT_RETENTION.saturating_sub(Duration::from_secs(1)));

    assert_eq!(record(&pool, 1, past_retention).await, 1);
    assert_eq!(record(&pool, 2, within_retention).await, 1);
    assert_eq!(
        record(&pool, 2, within_retention).await,
        0,
        "a repeat records nothing"
    );
    record(&pool, 3, now).await;
    assert_eq!(kept_keys(&pool).await, [2, 3]);

    sqlx::query(
        "WITH RECURSIVE counter(value) AS ( \
             SELECT 100 UNION ALL SELECT value + 1 FROM counter WHERE value < ?1 \
         ) \
         INSERT INTO client_event \
         (event_key, occurred_at_unix_ms, received_at_unix_ms, page_visible, kind, detail) \
         SELECT value, 1, ?2, 1, 'page_hidden', '{}' FROM counter",
    )
    .bind(i64::from(CLIENT_EVENTS_STORED_MAX) + 100)
    .bind(now.unix_millis())
    .execute(&pool)
    .await
    .unwrap();
    record(&pool, 4, now).await;
    let kept = kept_keys(&pool).await;
    assert_eq!(kept.len(), CLIENT_EVENTS_STORED_MAX as usize);
    assert_eq!(kept.last(), Some(&4), "the latest report stays");
    assert!(
        !kept.contains(&2) && !kept.contains(&3),
        "the earliest to arrive go first"
    );
}
