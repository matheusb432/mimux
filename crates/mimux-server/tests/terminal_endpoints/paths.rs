//! Resolves paths under terminal cells and lists terminal session directories against each
//! project's quick-read policy.

use std::path::PathBuf;

use mimux_wire::pb::{
    ErrorDetail, ErrorReason, file_service_client::FileServiceClient,
    project_service_client::ProjectServiceClient,
    terminal_session_service_client::TerminalSessionServiceClient,
};
use prost::Message as _;

use super::{Channel, common, support};

/// A server whose tmux draws every session's pane in `WRK`, which holds `docs/spec.md`,
/// `docs/build.log`, `docs/drafts`, `db/updates/add.md` and a build copy of it under `bin/Debug/`,
/// and `api.md` in both `api/` and `db/`, beside a home holding `notes.md`. Session `work` belongs
/// to a project whose quick-read includes only Markdown, and `quiet` to one that disables it.
struct TerminalPathFixture {
    cwd: tempfile::TempDir,
    _tools: tempfile::TempDir,
    _server: support::ServerProcess,
    channel: Channel,
    work: PathBuf,
}

async fn terminal_path_fixture() -> TerminalPathFixture {
    use std::os::unix::fs::PermissionsExt as _;

    use mimux_models::{ProjectQuickReadMode, ViewableFileExtensions};

    let cwd = tempfile::tempdir().unwrap();
    let tools = tempfile::tempdir().unwrap();
    let work = cwd.path().join("WRK");
    std::fs::create_dir_all(work.join("docs/drafts")).unwrap();
    std::fs::write(work.join("docs/spec.md"), "# Spec").unwrap();
    std::fs::write(work.join("docs/build.log"), "").unwrap();
    for file in [
        "db/updates/add.md",
        "bin/Debug/db/updates/add.md",
        "db/api.md",
        "api/api.md",
    ] {
        let path = work.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "").unwrap();
    }
    std::fs::create_dir_all(cwd.path().join("home")).unwrap();
    std::fs::write(cwd.path().join("home/notes.md"), "").unwrap();
    let tmux = tools.path().join("tmux");
    std::fs::write(
        &tmux,
        format!(
            "#!/bin/sh\ncase \"$1\" in\n  \
             list-panes) printf '%s\\n' 'on bottom 0 1 0 0 79 23 {}' ;;\n  \
             *) exit 64 ;;\nesac\n",
            work.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&tmux, std::fs::Permissions::from_mode(0o755)).unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server_with_mux(port, cwd.path(), "tmux", tools.path())
    });
    let channel = support::connect(server.port()).await;
    let mut projects = ProjectServiceClient::new(channel.clone());
    for (id, session, mode) in [
        ("WRK", "work", ProjectQuickReadMode::Include),
        ("QUI", "quiet", ProjectQuickReadMode::Disabled),
    ] {
        let directory = cwd.path().join(id);
        std::fs::create_dir_all(&directory).unwrap();
        let mut project = support::new_project(id, id, &directory, session);
        project.quick_read_mode = mode;
        project.viewable_extensions =
            ViewableFileExtensions::try_new(vec!["md".to_owned()]).unwrap();
        projects
            .create_project(support::create_project_request(&project))
            .await
            .unwrap();
    }
    TerminalPathFixture {
        cwd,
        _tools: tools,
        _server: server,
        channel,
        work,
    }
}

#[tokio::test]
async fn terminal_paths_resolve_from_the_pane_under_the_cell_and_follow_quick_read_policy() {
    use mimux_wire::pb::{ResolveTerminalPathRequest, TerminalPath, TerminalPathKind};

    let fixture = terminal_path_fixture().await;
    let mut terminal = TerminalSessionServiceClient::new(fixture.channel.clone());
    let line = "see docs/spec.md, docs/build.log and docs/drafts. ~/notes.md";
    let mut resolve = async |session: &str, column| {
        terminal
            .resolve_terminal_path(ResolveTerminalPathRequest {
                session_name: session.to_owned(),
                host: None,
                row_cells: line.chars().map(String::from).collect(),
                column,
                row: 3,
            })
            .await
            .unwrap()
            .into_inner()
            .path
    };
    let path = |path: PathBuf, kind: TerminalPathKind, columns: std::ops::Range<u32>| {
        Some(TerminalPath {
            path: path.to_string_lossy().into_owned(),
            kind: kind.into(),
            column_start: columns.start,
            column_end: columns.end,
        })
    };
    let work = &fixture.work;

    assert_eq!(
        resolve("work", 6).await,
        path(work.join("docs/spec.md"), TerminalPathKind::File, 4..16)
    );
    assert_eq!(resolve("work", 20).await, None, "the policy excludes logs");
    assert_eq!(
        resolve("work", 44).await,
        path(
            work.join("docs/drafts"),
            TerminalPathKind::Directory,
            37..48
        )
    );
    let notes = fixture.cwd.path().join("home/notes.md");
    assert_eq!(
        resolve("work", 55).await,
        path(notes, TerminalPathKind::File, 50..60)
    );
    assert_eq!(resolve("work", 3).await, None, "a space");
    assert_eq!(
        resolve("outside", 20).await,
        path(work.join("docs/build.log"), TerminalPathKind::File, 18..32),
        "sessions outside every project offer every file"
    );
    assert_eq!(resolve("quiet", 44).await, None);
}

#[tokio::test]
async fn files_named_without_their_folder_resolve_to_the_shallowest_match_beneath_the_pane() {
    use mimux_wire::pb::{ResolveTerminalPathRequest, TerminalPath, TerminalPathKind};

    let fixture = terminal_path_fixture().await;
    let mut terminal = TerminalSessionServiceClient::new(fixture.channel.clone());
    let line = "applied add.md and updates/add.md; api.md is in two folders";
    let mut resolve = async |column| {
        terminal
            .resolve_terminal_path(ResolveTerminalPathRequest {
                session_name: "work".to_owned(),
                host: None,
                row_cells: line.chars().map(String::from).collect(),
                column,
                row: 0,
            })
            .await
            .unwrap()
            .into_inner()
            .path
    };
    let add = |columns: std::ops::Range<u32>| {
        Some(TerminalPath {
            path: fixture
                .work
                .join("db/updates/add.md")
                .to_string_lossy()
                .into_owned(),
            kind: TerminalPathKind::File.into(),
            column_start: columns.start,
            column_end: columns.end,
        })
    };

    assert_eq!(resolve(9).await, add(8..14));
    assert_eq!(resolve(20).await, add(19..33));
    assert_eq!(resolve(36).await, None, "two files tie for the name");
}

#[tokio::test]
async fn terminal_session_listings_keep_folders_and_the_files_quick_read_allows() {
    use mimux_wire::pb::{ListDirectoryRequest, TerminalSessionDirectory, list_directory_request};

    let fixture = terminal_path_fixture().await;
    let mut files = FileServiceClient::new(fixture.channel.clone());
    let list = |session: &str| ListDirectoryRequest {
        target: Some(list_directory_request::Target::TerminalSession(
            TerminalSessionDirectory {
                session_name: session.to_owned(),
                host: None,
                path: fixture.work.join("docs").to_string_lossy().into_owned(),
            },
        )),
        ..ListDirectoryRequest::default()
    };
    let listing = files
        .list_directory(list("work"))
        .await
        .unwrap()
        .into_inner()
        .directory
        .unwrap();
    assert_eq!(
        listing
            .entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>(),
        ["drafts", "spec.md"]
    );
    let refused = files.list_directory(list("quiet")).await.unwrap_err();
    assert_eq!(refused.code(), tonic::Code::FailedPrecondition);
    assert_eq!(
        ErrorDetail::decode(refused.details()).unwrap().reason(),
        ErrorReason::QuickReadDisabled
    );
}
