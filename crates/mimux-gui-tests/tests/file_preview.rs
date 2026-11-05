#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

//! Reads invented files and folders through a real server into what the viewer shows, and
//! resolves paths in a session's terminal rows.

use std::path::Path;

use mimux_gui::{
    file_preview::{FilePreview, FilePreviewContent, ReadFilePreviewError},
    session_files::{FolderEntry, FolderListing, ResolvedTerminalPath, SessionFiles},
};
use mimux_models::{
    HostSession, SessionName,
    file_preview::{markdown::MarkdownLink, syntax_tokens::SyntaxTokenClass},
    files::AbsoluteFilePath,
    terminal::{TerminalCell, TerminalPathKind, TerminalRowCells},
};
use support::{Server, write_executable};

mod support;

fn server() -> (tempfile::TempDir, Server) {
    let executables = tempfile::tempdir().unwrap();
    write_executable(executables.path(), "tmux", "#!/bin/sh\nexit 0\n");
    let server = Server::start(executables.path(), "");
    (executables, server)
}

fn absolute(path: &Path) -> AbsoluteFilePath {
    AbsoluteFilePath::try_new(path.to_str().unwrap().to_owned()).unwrap()
}

/// A session on this machine that no project owns, so quick-read's default shows every file.
fn session() -> HostSession {
    HostSession::local(SessionName::try_new("itest".to_owned()).unwrap())
}

async fn read(files: &SessionFiles, path: &Path) -> FilePreview {
    files.read_file(&session(), absolute(path)).await.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn files_read_into_highlighted_rendered_and_unsupported_previews() {
    let (_executables, server) = server();
    let files = tempfile::tempdir().unwrap();
    let main = files.path().join("main.rs");
    std::fs::write(&main, "fn main() {}\n").unwrap();
    let notes = files.path().join("notes.md");
    std::fs::write(&notes, "# Invented\n\nSee [main](main.rs).\n").unwrap();
    let blob = files.path().join("blob.bin");
    std::fs::write(&blob, [0x00, 0x9f, 0x92, 0x96]).unwrap();
    let reader = SessionFiles::new(server.client().await, tokio::runtime::Handle::current());

    let source = read(&reader, &main).await;
    assert_eq!(source.path().as_path(), main);
    assert_eq!(source.byte_length(), b"fn main() {}\n".len());
    assert!(
        matches!(source.content(), FilePreviewContent::Text(text)
        if text.segments().any(|(text, class)| {
            text == "fn" && class == Some(SyntaxTokenClass::Keyword)
        })),
        "{source:?}"
    );

    let notes_preview = read(&reader, &notes).await;
    let main_link = MarkdownLink::File(main.to_str().unwrap().to_owned());
    let see_main_chars = "Invented\n\nSee ".chars().count();
    assert!(
        matches!(notes_preview.content(), FilePreviewContent::Markdown(markdown)
        if markdown.rendered().is_some_and(|document| {
            document.link_at(see_main_chars) == Some(&main_link)
        })),
        "{notes_preview:?}"
    );

    let blob_preview = read(&reader, &blob).await;
    assert_eq!(blob_preview.byte_length(), 4);
    assert!(
        matches!(blob_preview.content(), FilePreviewContent::Unsupported),
        "{blob_preview:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn text_files_preview_as_text_whatever_their_names_suggest() {
    let (_executables, server) = server();
    let files = tempfile::tempdir().unwrap();
    let reader = SessionFiles::new(server.client().await, tokio::runtime::Handle::current());

    for name in ["schema.sql", "app.ts", "Main.java", "run.pl"] {
        let path = files.path().join(name);
        std::fs::write(&path, "invented text\n").unwrap();

        let preview = read(&reader, &path).await;

        assert!(
            matches!(preview.content(), FilePreviewContent::Text(text)
            if text.segments().map(|(text, _)| text).collect::<String>() == "invented text\n"),
            "{preview:?}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn missing_files_and_directories_fail_with_their_reasons() {
    let (_executables, server) = server();
    let files = tempfile::tempdir().unwrap();
    let reader = SessionFiles::new(server.client().await, tokio::runtime::Handle::current());

    let missing = reader
        .read_file(&session(), absolute(&files.path().join("gone.md")))
        .await
        .unwrap_err();
    assert!(
        matches!(missing, ReadFilePreviewError::NotFound),
        "{missing:?}"
    );
    let directory = reader
        .read_file(&session(), absolute(files.path()))
        .await
        .unwrap_err();
    assert!(
        matches!(directory, ReadFilePreviewError::NotFile),
        "{directory:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn paths_in_a_terminal_row_resolve_and_their_folders_list() {
    let (_executables, server) = server();
    let files = tempfile::tempdir().unwrap();
    let docs = files.path().join("docs");
    std::fs::create_dir(&docs).unwrap();
    std::fs::write(docs.join("notes.md"), "# Invented\n").unwrap();
    std::fs::create_dir(docs.join("drafts")).unwrap();
    let session_files = SessionFiles::new(server.client().await, tokio::runtime::Handle::current());
    let text = format!("see {}, then", docs.join("notes.md").display());
    let row = TerminalRowCells::try_new(text.chars().map(String::from).collect()).unwrap();
    let cell = TerminalCell { column: 6, row: 0 };

    let resolved = session_files
        .resolve_path(&session(), row.clone(), cell)
        .await
        .unwrap();
    let end = u16::try_from(text.find(',').unwrap()).unwrap();
    assert_eq!(
        resolved,
        Some(ResolvedTerminalPath {
            path: absolute(&docs.join("notes.md")),
            kind: TerminalPathKind::File,
            columns: 4..end,
        })
    );
    let on_a_word = TerminalCell { column: 1, row: 0 };
    assert_eq!(
        session_files
            .resolve_path(&session(), row, on_a_word)
            .await
            .unwrap(),
        None
    );

    let listing = session_files
        .list_folder(&session(), absolute(&docs))
        .await
        .unwrap();
    assert_eq!(
        listing,
        FolderListing {
            entries: vec![
                FolderEntry {
                    name: "drafts".to_owned(),
                    kind: TerminalPathKind::Directory,
                    size_bytes: listing.entries[0].size_bytes,
                },
                FolderEntry {
                    name: "notes.md".to_owned(),
                    kind: TerminalPathKind::File,
                    size_bytes: Some(11),
                },
            ],
            truncated: false,
        }
    );
}
