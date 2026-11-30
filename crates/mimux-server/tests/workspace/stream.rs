//! One server's record stream: an announcement, the records after a cursor, then each change.

use mimux_models::workspace::{WorkspaceRecordId, WorkspaceRecordValue};
use mimux_wire::pb;

use super::{Sent, next_sent, record_where, spawn_hermetic, support};

#[tokio::test]
async fn a_stream_announces_the_store_sends_its_records_and_follows_each_change() {
    let root = tempfile::tempdir().unwrap();
    let server = spawn_hermetic(root.path());
    let mut stream = support::open_stream(
        server.port(),
        pb::stream_open::Request::Workspace(pb::WatchWorkspaceRequest::default()),
    )
    .await;

    let announcement = match next_sent(&mut stream).await {
        Some(Sent::Announcement(announcement)) => Some(announcement),
        _ => None,
    }
    .unwrap();
    assert_eq!(announcement.machine.as_ref(), support::HOST_NAME);
    let settings = record_where(&mut stream, |id| *id == WorkspaceRecordId::SystemSettings)
        .await
        .unwrap();
    assert!(settings.value().is_some());

    let mut settings_client = pb::system_settings_service_client::SystemSettingsServiceClient::new(
        support::connect(server.port()).await,
    );
    settings_client
        .set_file_icon_theme(pb::SetFileIconThemeRequest {
            file_icon_theme: pb::FileIconTheme::Material.into(),
        })
        .await
        .unwrap();
    let changed = record_where(&mut stream, |id| *id == WorkspaceRecordId::SystemSettings)
        .await
        .unwrap();
    assert!(changed.sync_rev() > settings.sync_rev());
    assert!(matches!(
        changed.value(),
        Some(WorkspaceRecordValue::SystemSettings(settings))
            if settings.file_icon_theme == "material"
    ));

    let mut resumed = support::open_stream(
        server.port(),
        pb::stream_open::Request::Workspace(pb::WatchWorkspaceRequest {
            cursor: Some(pb::WorkspaceCursor {
                incarnation: announcement.incarnation.get(),
                sync_rev: changed.sync_rev().get(),
            }),
            ..pb::WatchWorkspaceRequest::default()
        }),
    )
    .await;
    assert!(matches!(
        next_sent(&mut resumed).await,
        Some(Sent::Announcement(_))
    ));
    settings_client
        .set_file_icon_theme(pb::SetFileIconThemeRequest {
            file_icon_theme: pb::FileIconTheme::CatppuccinMacchiato.into(),
        })
        .await
        .unwrap();
    let page = match next_sent(&mut resumed).await {
        Some(Sent::Records(page)) => Some(page),
        _ => None,
    }
    .unwrap();
    assert!(
        page.records()
            .iter()
            .all(|record| record.sync_rev > changed.sync_rev())
    );
    assert_eq!(
        announcement.format,
        mimux_replica_models::REPLICA_FORMAT,
        "the stream announces the format its records take"
    );
}
