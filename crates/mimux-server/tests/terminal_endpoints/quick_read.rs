//! Detects files in named terminal output under each project's quick-read policy.

use std::time::Duration;

use futures_util::SinkExt;
use mimux_models::{RecentFilePath, RecentFiles};
use mimux_wire::pb::project_service_client::ProjectServiceClient;

use super::{
    TimeoutAction, collect_terminal_output, common, connect_named_terminal, next_recent_files,
    next_server_frame, send_terminal_input, support,
};

#[tokio::test]
async fn named_terminal_detects_files_and_replays_session_history_after_reconnect() {
    let tmp = tempfile::tempdir().unwrap();
    let detected_path = tmp.path().join("agent-note.md");
    std::fs::write(&detected_path, "quick read\n").unwrap();
    let tmux = common::stub_tmux_echo_args();
    let tmux = tmux.to_str().unwrap();
    let server = support::spawn_on_free_port(|port| common::spawn_server(port, tmp.path(), tmux));
    let mut ws = connect_named_terminal(server.port(), "itest").await;

    assert!(next_recent_files(&mut ws).await.is_empty());
    send_terminal_input(
        &mut ws,
        format!("{}\n", detected_path.display()).into_bytes(),
    )
    .await;

    let detected = next_recent_files(&mut ws).await;
    assert_eq!(
        detected.iter().map(ToString::to_string).collect::<Vec<_>>(),
        [detected_path.to_string_lossy()]
    );
    ws.close().await.unwrap();
    drop(ws);

    let mut reconnected = connect_named_terminal(server.port(), "itest").await;
    assert_eq!(next_recent_files(&mut reconnected).await, detected);
    let _ = reconnected.close().await;
}

async fn next_recent_files_update(
    ws: &mut super::TestWebTransport,
) -> mimux_wire::terminal::TerminalRecentFilesUpdate {
    loop {
        if let mimux_wire::terminal::TerminalServerFrame::RecentFiles(update) =
            next_server_frame(ws).await
        {
            return update;
        }
    }
}

#[tokio::test]
async fn a_reconnect_holding_the_session_list_hears_only_later_files() {
    use mimux_models::HostSession;
    use mimux_wire::terminal::{
        TerminalHello, TerminalRecentFilesUpdate, TerminalServerFrame, TerminalTarget,
        TerminalVisibility, encode_terminal_hello, recent_files_fingerprint,
    };

    let tmp = tempfile::tempdir().unwrap();
    let first_path = tmp.path().join("first.md");
    let later_path = tmp.path().join("later.md");
    std::fs::write(&first_path, "first\n").unwrap();
    std::fs::write(&later_path, "later\n").unwrap();
    let tmux = common::stub_tmux_echo_args();
    let tmux = tmux.to_str().unwrap();
    let server = support::spawn_on_free_port(|port| common::spawn_server(port, tmp.path(), tmux));
    let mut ws = connect_named_terminal(server.port(), "itest").await;
    assert!(next_recent_files(&mut ws).await.is_empty());
    send_terminal_input(&mut ws, format!("{}\n", first_path.display()).into_bytes()).await;
    let held = next_recent_files(&mut ws).await;
    ws.close().await.unwrap();
    drop(ws);

    let hello = encode_terminal_hello(&TerminalHello {
        target: TerminalTarget::Named(HostSession::local(
            mimux_models::terminal::SessionName::try_new("itest".to_owned()).unwrap(),
        )),
        dimensions: super::terminal_dimensions(),
        visibility: TerminalVisibility::Shown,
        output_cadence: None,
        held_recent_files: Some(recent_files_fingerprint(&held)),
    });
    let mut reconnected = super::TestWebTransport::new(
        support::open_stream(
            server.port(),
            mimux_wire::pb::stream_open::Request::Terminal(hello),
        )
        .await,
    );
    assert!(matches!(
        next_server_frame(&mut reconnected).await,
        TerminalServerFrame::Hello { .. }
    ));
    send_terminal_input(
        &mut reconnected,
        format!("{}\n", later_path.display()).into_bytes(),
    )
    .await;
    let first_recent_files = tokio::time::timeout(
        Duration::from_secs(3),
        next_recent_files_update(&mut reconnected),
    )
    .await
    .unwrap();
    assert_eq!(
        first_recent_files,
        TerminalRecentFilesUpdate::Prepended(
            RecentFiles::try_new(vec![RecentFilePath::try_new(later_path).unwrap()]).unwrap()
        ),
        "the list the client holds is not sent again"
    );
    let _ = reconnected.close().await;
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "one protocol journey verifies shared policy, live pruning and disabled-session responsiveness"
)]
async fn project_quick_read_policy_updates_live_streams_shared_by_two_profiles() {
    use mimux_models::{ProjectQuickReadMode, ViewableFileExtensions};
    use mimux_wire::pb::{
        AddProfileProjectsRequest, CreateProfileRequest, UpdateProjectRequest,
        profile_service_client::ProfileServiceClient,
    };
    let tmp = tempfile::tempdir().unwrap();
    let markdown = tmp.path().join("note.MD");
    let rust = tmp.path().join("code.rs");
    std::fs::write(&markdown, "note").unwrap();
    std::fs::write(&rust, "fn main() {}").unwrap();
    let tmux = common::stub_tmux_echo_args();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, tmp.path(), tmux.to_str().unwrap())
    });
    let channel = support::connect(server.port()).await;
    let mut projects = ProjectServiceClient::new(channel.clone());
    let project = mimux_models::NewProject {
        quick_read_mode: ProjectQuickReadMode::Include,
        viewable_extensions: ViewableFileExtensions::try_new([".MD"].map(str::to_owned).to_vec())
            .unwrap(),
        ..support::new_project("MUX", "Mimux", tmp.path(), "itest")
    };
    projects
        .create_project(support::create_project_request(&project))
        .await
        .unwrap();
    let mut profiles = ProfileServiceClient::new(channel);
    for name in ["work", "personal"] {
        let profile_id = profiles
            .create_profile(CreateProfileRequest {
                profile_name: name.to_owned(),
            })
            .await
            .unwrap()
            .into_inner()
            .profile_id;
        profiles
            .add_profile_projects(AddProfileProjectsRequest {
                profile_id,
                project_ids: vec!["MUX".to_owned()],
            })
            .await
            .unwrap();
    }
    let mut first = connect_named_terminal(server.port(), "itest").await;
    let mut second = connect_named_terminal(server.port(), "itest").await;
    assert!(next_recent_files(&mut first).await.is_empty());
    assert!(next_recent_files(&mut second).await.is_empty());
    let output = format!("{} {}\n", markdown.display(), rust.display()).into_bytes();
    send_terminal_input(&mut first, output.clone()).await;
    for stream in [&mut first, &mut second] {
        assert_eq!(
            next_recent_files(stream)
                .await
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>(),
            [markdown.to_string_lossy()]
        );
    }
    for (mode, expected) in [
        (ProjectQuickReadMode::Exclude, Some(&rust)),
        (ProjectQuickReadMode::Disabled, None),
    ] {
        let changes = mimux_models::ProjectChanges {
            quick_read_mode: mimux_models::SetField::Set(mode),
            ..mimux_models::ProjectChanges::default()
        };
        projects
            .update_project(UpdateProjectRequest {
                project_id: "MUX".to_owned(),
                changes: Some((&changes).into()),
                acknowledged_warnings: Vec::new(),
            })
            .await
            .unwrap();
        assert!(next_recent_files(&mut first).await.is_empty());
        assert!(next_recent_files(&mut second).await.is_empty());
        if let Some(expected) = expected {
            send_terminal_input(&mut first, output.clone()).await;
            let expected =
                RecentFiles::try_new(vec![RecentFilePath::try_new(expected.clone()).unwrap()])
                    .unwrap();
            assert_eq!(next_recent_files(&mut first).await, expected);
            assert_eq!(next_recent_files(&mut second).await, expected);
        }
    }
    send_terminal_input(&mut first, b"typing-while-disabled\n".to_vec()).await;
    let echoed = collect_terminal_output(
        &mut first,
        Duration::from_secs(3),
        Duration::from_millis(100),
        TimeoutAction::Continue,
        |bytes| String::from_utf8_lossy(bytes).contains("typing-while-disabled"),
    )
    .await;
    assert!(String::from_utf8_lossy(&echoed).contains("typing-while-disabled"));
    let mut reconnected = connect_named_terminal(server.port(), "itest").await;
    assert!(next_recent_files(&mut reconnected).await.is_empty());
    let changes = mimux_models::ProjectChanges {
        quick_read_mode: mimux_models::SetField::Set(ProjectQuickReadMode::All),
        ..mimux_models::ProjectChanges::default()
    };
    projects
        .update_project(UpdateProjectRequest {
            project_id: "MUX".to_owned(),
            changes: Some((&changes).into()),
            acknowledged_warnings: Vec::new(),
        })
        .await
        .unwrap();
    send_terminal_input(&mut first, output).await;
    assert_eq!(next_recent_files(&mut first).await.len(), 2);
    let _ = first.close().await;
    let _ = second.close().await;
    let _ = reconnected.close().await;
}

#[tokio::test]
async fn quick_read_does_not_feed_back_when_viewing_the_default_server_log() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = tempfile::tempdir().unwrap();
    let tmux = tmp.path().join("tmux");
    std::fs::write(
        &tmux,
        r#"#!/bin/sh
case "$*" in
  'has-session -t =itest') exit 0 ;;
  '-N -u -T sync set-option -w -t =itest: window-size smallest ; attach-session -t =itest')
    stty -echo
    printf 'seed.md\n'
    exec tail -n 0 -f "$XDG_STATE_HOME/mimux/logs/mimux-server.jsonl" ;;
  'display-message -p -t =itest: #{pane_current_path}')
    printf 'lookup\n' >> directory-queries
    pwd ;;
  *) exit 64 ;;
esac
"#,
    )
    .unwrap();
    std::fs::set_permissions(&tmux, std::fs::Permissions::from_mode(0o755)).unwrap();
    let queries = tmp.path().join("directory-queries");
    std::fs::write(&queries, "").unwrap();
    std::fs::write(tmp.path().join("seed.md"), "seed\n").unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, tmp.path(), tmux.to_str().unwrap())
    });
    let mut ws = connect_named_terminal(server.port(), "itest").await;
    assert!(next_recent_files(&mut ws).await.is_empty());
    assert_eq!(
        next_recent_files(&mut ws)
            .await
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>(),
        [tmp.path().join("seed.md").to_string_lossy()]
    );
    // Keep consuming the live log for several detection batches after the sole seed output.
    collect_terminal_output(
        &mut ws,
        Duration::from_secs(5),
        Duration::from_millis(200),
        TimeoutAction::Continue,
        |_| false,
    )
    .await;
    let calls = std::fs::read_to_string(&queries).unwrap().lines().count();
    assert_eq!(
        calls, 1,
        "directory inspection logs triggered {calls} lookups"
    );
    let _ = ws.close().await;
}

#[tokio::test]
async fn quick_read_coalesces_redraws_and_refreshes_the_working_directory() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = tempfile::tempdir().unwrap();
    let tmux = tmp.path().join("tmux");
    std::fs::write(
        &tmux,
        r#"#!/bin/sh
case "$*" in
  'has-session -t =itest') exit 0 ;;
  '-N -u -T sync set-option -w -t =itest: window-size smallest ; attach-session -t =itest') stty -echo; exec cat ;;
  'display-message -p -t =itest: #{pane_current_path}')
    printf 'lookup\n' >> directory-queries
    cat pane-directory ;;
  *) exit 64 ;;
esac
"#,
    )
    .unwrap();
    std::fs::set_permissions(&tmux, std::fs::Permissions::from_mode(0o755)).unwrap();
    let queries = tmp.path().join("directory-queries");
    std::fs::write(&queries, "").unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, tmp.path(), tmux.to_str().unwrap())
    });
    let mut ws = connect_named_terminal(server.port(), "itest").await;
    assert!(next_recent_files(&mut ws).await.is_empty());

    for (index, directory) in ["first", "second"].into_iter().enumerate() {
        let directory = tmp.path().join(directory);
        std::fs::create_dir(&directory).unwrap();
        let first = directory.join("first.md");
        let second = directory.join("second.md");
        std::fs::write(&first, "first\n").unwrap();
        std::fs::write(&second, "second\n").unwrap();
        std::fs::write(
            tmp.path().join("pane-directory"),
            format!("{}\n", directory.display()),
        )
        .unwrap();
        send_terminal_input(
            &mut ws,
            "missing.log first.md second.md first.md\n"
                .repeat(60)
                .into_bytes(),
        )
        .await;

        let files = next_recent_files(&mut ws).await;
        assert_eq!(
            files
                .iter()
                .take(2)
                .map(RecentFilePath::as_path)
                .collect::<Vec<_>>(),
            [first.as_path(), second.as_path()]
        );
        assert_eq!(
            std::fs::read_to_string(&queries).unwrap().lines().count(),
            index + 1,
            "each redraw burst must share one fresh directory lookup"
        );
    }
    let started = tokio::time::Instant::now();
    let mut redraws = tokio::time::interval(Duration::from_millis(25));
    while started.elapsed() < Duration::from_secs(3) {
        tokio::select! {
            _ = redraws.tick() => {
                send_terminal_input(&mut ws, b"missing.log first.md second.md first.md\n".to_vec()).await;
            }
            _ = next_server_frame(&mut ws) => {}
        }
    }
    let calls = std::fs::read_to_string(&queries).unwrap().lines().count() - 2;
    assert!(
        (2..=3).contains(&calls),
        "continuous redraws caused {calls} lookups in three seconds"
    );
    ws.close().await.unwrap();
}
