#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

//! Reads invented files through a real server's file service into the previews the viewer shows.

use std::path::Path;

use mimux_gui::file_preview::{
    FilePreview, FilePreviewContent, FilePreviewReader, ReadFilePreviewError,
};
use mimux_models::{
    file_preview::{markdown::MarkdownLink, syntax_tokens::SyntaxTokenClass},
    files::AbsoluteFilePath,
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

async fn read(reader: &FilePreviewReader, path: &Path) -> FilePreview {
    reader.read(absolute(path)).await.unwrap()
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
    let reader = FilePreviewReader::new(server.client().await, tokio::runtime::Handle::current());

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
async fn missing_files_and_directories_fail_with_their_reasons() {
    let (_executables, server) = server();
    let files = tempfile::tempdir().unwrap();
    let reader = FilePreviewReader::new(server.client().await, tokio::runtime::Handle::current());

    let missing = reader
        .read(absolute(&files.path().join("gone.md")))
        .await
        .unwrap_err();
    assert!(
        matches!(missing, ReadFilePreviewError::NotFound),
        "{missing:?}"
    );
    let directory = reader.read(absolute(files.path())).await.unwrap_err();
    assert!(
        matches!(directory, ReadFilePreviewError::NotFile),
        "{directory:?}"
    );
}
