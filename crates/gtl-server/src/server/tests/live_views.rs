use std::time::Duration;

use gtl_infra::{app_state::SqliteAppState, testing::TestRepository};
use gtl_wire::{
    proto, v1,
    viewer::{ViewerActiveState, ViewerShell},
};
use tonic::transport::Channel;

use super::{ServerHarness, TestResult};

type Client = v1::viewer_service_client::ViewerServiceClient<Channel>;

async fn shell(client: &mut Client) -> TestResult<ViewerShell> {
    Ok(proto::viewer::decode_get_viewer_shell_response(
        client
            .get_viewer_shell(v1::GetViewerShellRequest {})
            .await?
            .into_inner(),
    )?)
}

pub(super) async fn ready_shell(client: &mut Client) -> TestResult<ViewerShell> {
    loop {
        let shell = shell(client).await?;
        if matches!(&shell.active, ViewerActiveState::Ready { view }
            if view.row_source == gtl_wire::viewer::ViewerRowSourceState::Ready)
        {
            return Ok(shell);
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn next_check(
    stream: &mut tonic::Streaming<v1::WatchViewerResponse>,
) -> TestResult<v1::ViewerLiveCheck> {
    tokio::time::timeout(Duration::from_secs(10), async {
        while let Some(event) = stream.message().await? {
            if let Some(check) = event.live_check {
                return Ok(check);
            }
        }
        Err("watch ended".into())
    })
    .await?
}

#[tokio::test(flavor = "multi_thread")]
async fn live_watch_tracks_head_identity_recovers_and_catches_up_after_disconnect() -> TestResult {
    let directory = tempfile::tempdir()?;
    let repository = TestRepository::init(directory.path().join("repo"));
    repository.write("work.txt", "base\n");
    repository.commit_all("base");
    repository.git(&["switch", "-qc", "feature"]);
    repository.git(&["branch", "--set-upstream-to", "main"]);
    let database = SqliteAppState::open_for_test(directory.path()).await?;
    super::seed_live_tabs(&database, [super::working_tree_recipe(repository.root())]).await?;
    let server = ServerHarness::start(directory.path(), None).await?;
    let mut client = v1::viewer_service_client::ViewerServiceClient::new(server.native_channel());
    let initial = tokio::time::timeout(Duration::from_secs(10), ready_shell(&mut client)).await??;
    super::wait_for_history(&mut client).await?;
    let tab_id = initial.tabs[0].id;
    let request = v1::WatchViewerRequest {
        live_tab_id: Some(tab_id.into()),
        project_ids: Vec::new(),
    };
    let mut stream = client.watch_viewer(request).await?.into_inner();
    assert!(next_check(&mut stream).await?.failure.is_none());
    let initial = shell(&mut client).await?;
    repository.write("work.txt", "uncommitted\n");
    assert!(next_check(&mut stream).await?.failure.is_none());
    assert_eq!(shell(&mut client).await?.version, initial.version);
    repository.git(&["commit", "--allow-empty", "-qm", "new HEAD"]);
    assert!(next_check(&mut stream).await?.failure.is_none());
    let committed = shell(&mut client).await?;
    assert!(committed.version > initial.version);
    repository.git(&["switch", "-qc", "same-commit"]);
    assert!(next_check(&mut stream).await?.failure.is_none());
    let switched = shell(&mut client).await?;
    assert!(switched.version > committed.version);
    repository.git(&["switch", "--detach", "-q"]);
    assert!(next_check(&mut stream).await?.failure.is_none());
    let detached = shell(&mut client).await?;
    assert!(detached.version > switched.version);
    repository.git(&["commit", "--amend", "--allow-empty", "-qm", "amended HEAD"]);
    assert!(next_check(&mut stream).await?.failure.is_none());
    let amended = shell(&mut client).await?;
    assert!(amended.version > detached.version);
    std::fs::rename(
        repository.path().join(".git"),
        repository.path().join("git-unavailable"),
    )?;
    assert_eq!(
        next_check(&mut stream)
            .await?
            .failure
            .and_then(proto::failure::decode_failure),
        Some(gtl_models::failure::Failure::Unexpected)
    );
    assert_eq!(shell(&mut client).await?, amended);
    std::fs::rename(
        repository.path().join("git-unavailable"),
        repository.path().join(".git"),
    )?;
    assert!(next_check(&mut stream).await?.failure.is_none());
    drop(stream);
    repository.git(&["commit", "--allow-empty", "-qm", "while disconnected"]);
    tokio::time::sleep(Duration::from_millis(2200)).await;
    assert_eq!(shell(&mut client).await?.version, amended.version);
    let mut stream = client
        .watch_viewer(v1::WatchViewerRequest {
            live_tab_id: Some(tab_id.into()),
            project_ids: Vec::new(),
        })
        .await?
        .into_inner();
    assert!(next_check(&mut stream).await?.failure.is_none());
    assert!(shell(&mut client).await?.version > amended.version);
    server.stop().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn local_row_content_ids_invalidate_same_stats_edits_through_grpc() -> TestResult {
    use std::fmt::Write as _;

    let directory = tempfile::tempdir()?;
    let repository = TestRepository::init(directory.path().join("repo"));
    let mut original = String::new();
    for index in 0..30 {
        writeln!(&mut original, "line {index}")?;
    }
    repository.write("work.txt", &original);
    repository.commit_all("base");
    repository.write("work.txt", original.replace("line 15", "alpha"));
    let database = SqliteAppState::open_for_test(directory.path()).await?;
    super::seed_live_tabs(&database, [super::working_tree_recipe(repository.root())]).await?;
    let settings = directory.path().join("settings.toml");
    std::fs::write(&settings, "")?;
    let server = ServerHarness::start(directory.path(), Some(settings)).await?;
    let mut client = v1::viewer_service_client::ViewerServiceClient::new(server.native_channel());
    let first = tokio::time::timeout(Duration::from_secs(10), ready_shell(&mut client)).await??;
    let ViewerActiveState::Ready { view: first } = first.active else {
        return Err("expected initial ready view".into());
    };
    repository.write("work.txt", original.replace("line 15", "bravo"));
    client
        .refresh_viewer_tab(v1::RefreshViewerTabRequest {
            tab_id: first.identity.tab_id.into(),
        })
        .await?;
    let second = tokio::time::timeout(Duration::from_secs(10), ready_shell(&mut client)).await??;
    let ViewerActiveState::Ready { view: second } = second.active else {
        return Err("expected refreshed ready view".into());
    };
    assert_eq!(first.files[0].added, second.files[0].added);
    assert_eq!(first.files[0].removed, second.files[0].removed);
    assert_ne!(first.content_id, second.content_id);
    let full = client
        .set_viewer_preference(v1::SetViewerPreferenceRequest {
            preference: Some(v1::set_viewer_preference_request::Preference::Density(
                v1::ViewerDiffDensity::Full as i32,
            )),
        })
        .await?
        .into_inner();
    let full = proto::viewer::decode_get_viewer_shell_response(v1::GetViewerShellResponse {
        shell: full.shell,
    })?;
    let ViewerActiveState::Ready { view: full } = full.active else {
        return Err("expected full-context ready view".into());
    };
    assert_eq!(full.files.len(), second.files.len());
    assert_eq!(full.commit_count, second.commit_count);
    let prepared =
        tokio::time::timeout(Duration::from_secs(10), ready_shell(&mut client)).await??;
    let ViewerActiveState::Ready { view: full } = prepared.active else {
        return Err("expected prepared full-context view".into());
    };
    assert_ne!(second.content_id, full.content_id);
    tokio::time::timeout(
        Duration::from_secs(10),
        assert_row_window(&mut client, &full),
    )
    .await??;
    let repeated = shell(&mut client).await?;
    assert!(
        matches!(repeated.active, ViewerActiveState::Ready { view } if view.content_id == full.content_id)
    );
    server.stop().await?;
    Ok(())
}

async fn assert_row_window(
    client: &mut Client,
    full: &gtl_wire::viewer::ViewerActiveView,
) -> TestResult {
    let mut stream = client
        .stream_viewer_rows(v1::StreamViewerRowsRequest {
            identity: Some(proto::viewer::encode_viewer_view_identity(full.identity)),
            file_id: None,
            row_range: None,
        })
        .await?
        .into_inner();
    let mut all_rows = Vec::new();
    while let Some(event) = stream.message().await? {
        let event = proto::viewer::decode_stream_viewer_rows_response(event)?;
        assert_eq!(event.identity, full.identity);
        if let gtl_wire::viewer::ViewerRowEvent::UnifiedRows { rows, .. } = event.event {
            all_rows.extend(rows);
        }
    }
    assert_eq!(all_rows.len(), full.files[0].row_count);
    assert_text_window(client, full, &all_rows[7..10]).await?;
    let mut window = client
        .stream_viewer_rows(v1::StreamViewerRowsRequest {
            identity: Some(proto::viewer::encode_viewer_view_identity(full.identity)),
            file_id: Some(full.files[0].id.as_str().to_owned()),
            row_range: Some(v1::ViewerRowRange { start: 7, count: 3 }),
        })
        .await?
        .into_inner();
    let mut window_rows = Vec::new();
    while let Some(event) = window.message().await? {
        match proto::viewer::decode_stream_viewer_rows_response(event)?.event {
            gtl_wire::viewer::ViewerRowEvent::FileStarted {
                row_count,
                start_row,
                ..
            } => {
                assert_eq!(row_count as usize, all_rows.len());
                assert_eq!(start_row, 7);
            }
            gtl_wire::viewer::ViewerRowEvent::UnifiedRows {
                start_row, rows, ..
            } => {
                assert_eq!(start_row as usize, 7 + window_rows.len());
                window_rows.extend(rows);
            }
            gtl_wire::viewer::ViewerRowEvent::FileFinished { end_row, .. } => {
                assert_eq!(end_row, 10);
            }
            event => return Err(format!("unexpected range event: {event:?}").into()),
        }
    }
    assert_eq!(window_rows, all_rows[7..10]);
    Ok(())
}

async fn assert_text_window(
    client: &mut Client,
    view: &gtl_wire::viewer::ViewerActiveView,
    expected_rows: &[gtl_wire::viewer::ViewerUnifiedRow],
) -> TestResult {
    use gtl_wire::viewer::{
        ReadViewerDiffText, ViewerDiffTextLine, ViewerRowRange, ViewerUnifiedRow,
    };
    let request = ReadViewerDiffText {
        identity: view.identity,
        file: view.files[0].id.clone(),
        row_range: ViewerRowRange::try_new(7, 3)?,
        old_side: false,
    };
    let response = client
        .read_viewer_diff_text(proto::viewer::text::encode_request(&request))
        .await?
        .into_inner();
    let lines = proto::viewer::text::decode_response(response)?;
    let expected = expected_rows
        .iter()
        .zip(request.row_range.start()..)
        .filter_map(|(row, row_index)| match row {
            ViewerUnifiedRow::Context(source) | ViewerUnifiedRow::Added(source) => source
                .new_line_number
                .map(|line_number| ViewerDiffTextLine {
                    line_number,
                    text: source.code.text.clone(),
                    row_index,
                }),
            ViewerUnifiedRow::Meta(_)
            | ViewerUnifiedRow::Hunk(_)
            | ViewerUnifiedRow::Removed(_) => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(lines, expected);
    Ok(())
}
