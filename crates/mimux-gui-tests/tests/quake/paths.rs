//! Paths in the quake's terminals: the server resolves them for the shown scratch session, which
//! lies outside every project, and the file viewer reads the file and lists its folder.

use mimux_gui::session_files::{ResolvedTerminalPath, SessionFiles};
use mimux_models::{
    files::AbsoluteFilePath,
    terminal::{TerminalCell, TerminalPathKind, TerminalRowCells},
};

use super::*;

fn absolute(path: &Path) -> AbsoluteFilePath {
    AbsoluteFilePath::try_new(path.to_str().unwrap().to_owned()).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_path_in_the_shown_scratch_session_resolves_and_opens_through_the_server() {
    let mut fixture = Fixture::start_quake("").await;
    fixture
        .window
        .until("started and attached its scratch session", |shell| {
            shows(shell, "quake", "ATTACHED quake")
        })
        .await;
    let (_, session) = fixture.window.shell.shown_terminal_session().unwrap();
    assert_eq!(session, local("quake"));
    let folder = tempfile::tempdir().unwrap();
    let notes = folder.path().join("notes.md");
    std::fs::write(&notes, "# Invented\n").unwrap();
    let files = SessionFiles::new(fixture.client.clone(), tokio::runtime::Handle::current());
    let text = format!("see {}, then", notes.display());
    let row = TerminalRowCells::try_new(text.chars().map(String::from).collect()).unwrap();

    let resolved = files
        .resolve_path(&session, row, TerminalCell { column: 6, row: 0 })
        .await
        .unwrap();
    let end = u16::try_from(text.find(',').unwrap()).unwrap();
    assert_eq!(
        resolved,
        Some(ResolvedTerminalPath {
            path: absolute(&notes),
            kind: TerminalPathKind::File,
            columns: 4..end,
        })
    );
    let preview = files.read_file(&session, absolute(&notes)).await.unwrap();
    assert_eq!(preview.path().as_path(), notes);
    let listing = files
        .list_folder(&session, absolute(folder.path()))
        .await
        .unwrap();
    let names: Vec<_> = listing
        .entries
        .iter()
        .map(|entry| entry.name.as_str())
        .collect();
    assert_eq!(names, ["notes.md"]);
}
