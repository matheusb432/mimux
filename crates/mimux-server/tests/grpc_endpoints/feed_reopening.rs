use std::time::Duration;

use mimux_wire::{feed_fingerprint::FeedFingerprint, pb};

use super::*;

async fn first<T: prost::Message + Default>(port: u16, request: pb::stream_open::Request) -> T {
    let mut stream = support::open_stream(port, request).await;
    tokio::time::timeout(Duration::from_secs(5), stream.message())
        .await
        .unwrap()
        .unwrap()
        .unwrap()
}

fn fingerprint(response: &impl prost::Message) -> u64 {
    FeedFingerprint::from_encoded(&response.encode_to_vec()).to_wire()
}

#[tokio::test]
async fn reopened_feeds_answer_unchanged_for_what_the_client_holds() {
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let port = server.port();
    let profile_id = ProfileServiceClient::new(connect(port).await)
        .ensure_active_profile(pb::EnsureActiveProfileRequest {})
        .await
        .unwrap()
        .into_inner()
        .profile_id;
    let settings_request = |held_fingerprint| {
        pb::stream_open::Request::SystemSettings(pb::WatchSystemSettingsRequest {
            held_fingerprint,
        })
    };
    let tabs_request = |held_fingerprint| {
        pb::stream_open::Request::ProfileTabs(pb::WatchProfileTerminalTabsRequest {
            profile_id,
            held_fingerprint,
        })
    };
    let hosts_request = |held_fingerprint| {
        pb::stream_open::Request::RemoteHosts(pb::WatchRemoteHostsRequest { held_fingerprint })
    };
    let agents_request = |held_summary_fingerprint| {
        pb::stream_open::Request::Agents(pb::WatchAgentsRequest {
            summary: true,
            held_summary_fingerprint,
            ..Default::default()
        })
    };
    let app_items_request = |held_summary_fingerprint| {
        pb::stream_open::Request::AppItems(pb::WatchAppItemsRequest {
            summary: true,
            held_summary_fingerprint,
            viewed_app_id: None,
        })
    };

    let settings: pb::WatchSystemSettingsResponse = first(port, settings_request(None)).await;
    let tabs: pb::WatchProfileTerminalTabsResponse = first(port, tabs_request(None)).await;
    let hosts: pb::WatchRemoteHostsResponse = first(port, hosts_request(None)).await;
    let agents: pb::WatchAgentsResponse = first(port, agents_request(None)).await;
    let app_items: pb::WatchAppItemsResponse = first(port, app_items_request(None)).await;
    assert!(settings.settings.is_some() && tabs.tabs.is_some() && agents.summary.is_some());

    let unchanged: pb::WatchSystemSettingsResponse =
        first(port, settings_request(Some(fingerprint(&settings)))).await;
    assert_eq!(
        unchanged,
        pb::WatchSystemSettingsResponse {
            unchanged: true,
            ..Default::default()
        }
    );
    let unchanged: pb::WatchProfileTerminalTabsResponse =
        first(port, tabs_request(Some(fingerprint(&tabs)))).await;
    assert!(unchanged.unchanged && unchanged.tabs.is_none());
    let unchanged: pb::WatchRemoteHostsResponse =
        first(port, hosts_request(Some(fingerprint(&hosts)))).await;
    assert!(unchanged.unchanged);
    let unchanged: pb::WatchAgentsResponse =
        first(port, agents_request(Some(fingerprint(&agents)))).await;
    assert!(unchanged.unchanged && unchanged.summary.is_none());
    let unchanged: pb::WatchAppItemsResponse =
        first(port, app_items_request(Some(fingerprint(&app_items)))).await;
    assert!(unchanged.unchanged);

    pb::system_settings_service_client::SystemSettingsServiceClient::new(connect(port).await)
        .set_file_icon_theme(pb::SetFileIconThemeRequest {
            file_icon_theme: pb::FileIconTheme::Material.into(),
        })
        .await
        .unwrap();
    let moved: pb::WatchSystemSettingsResponse =
        first(port, settings_request(Some(fingerprint(&settings)))).await;
    assert!(!moved.unchanged);
    assert_eq!(
        moved.settings.unwrap().file_icon_theme,
        i32::from(pb::FileIconTheme::Material)
    );
}
