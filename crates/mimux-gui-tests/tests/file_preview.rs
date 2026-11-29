#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

//! Reads invented files and folders through a real server into what the viewer shows, resolves
//! paths in a session's terminal rows, and copies another host's files here for applications.

use std::path::Path;

use mimux_gui::{
    file_preview::{FilePreview, FilePreviewContent, PREVIEW_TEXT_BYTES_MAX},
    remote_file_copies::RemoteFileCopies,
    session_files::{
        CopyHostFileError, FolderEntry, FolderListing, ReadFileError, ReadFilePreviewError,
        ResolvedTerminalPath, SessionFiles,
    },
};
use mimux_models::{
    HostSession, RemoteHost, SessionName,
    file_preview::{markdown::MarkdownLink, syntax_tokens::SyntaxTokenClass},
    files::AbsoluteFilePath,
    terminal::{TerminalCell, TerminalPathKind, TerminalRowCells},
};
use mimux_wire::{host_forward::encode_host_forward_reply, pb};
use prost::Message as _;
use support::{Server, write_executable};

use crate::support;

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
async fn a_file_past_the_bound_shows_its_start_even_when_a_character_straddles_the_bound() {
    let (_executables, server) = server();
    let files = tempfile::tempdir().unwrap();
    let path = files.path().join("long.txt");
    // After one ASCII byte, three-byte characters end one byte short of the bound and of the
    // byte after it, so the server's start ends on a whole character before the bound.
    let text = format!("a{}", "€".repeat(PREVIEW_TEXT_BYTES_MAX / "€".len() + 1));
    std::fs::write(&path, &text).unwrap();
    let reader = SessionFiles::new(server.client().await, tokio::runtime::Handle::current());

    let preview = read(&reader, &path).await;

    assert_eq!(preview.byte_length(), text.len());
    let shown = match preview.content() {
        FilePreviewContent::Text(shown) => Some(shown),
        _ => None,
    }
    .unwrap();
    assert!(shown.is_truncated());
    let shown_text: String = shown.segments().map(|(text, _)| text).collect();
    assert!(shown_text.starts_with("a€€"));
    assert!(shown_text.replace('\n', "").len() < PREVIEW_TEXT_BYTES_MAX);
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
        matches!(missing, ReadFilePreviewError::Read(ReadFileError::NotFound)),
        "{missing:?}"
    );
    let directory = reader
        .read_file(&session(), absolute(files.path()))
        .await
        .unwrap_err();
    assert!(
        matches!(
            directory,
            ReadFilePreviewError::Read(ReadFileError::NotFile)
        ),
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

/// The `ssh` of a host whose Mimux lists no panes, so the server holds it as answering, keeps
/// each `read-file` request it receives in `forwarded-read-file` beside it and answers with
/// `reply-read-file`; other commands fail.
const READ_FILE_SSH: &str = r#"#!/bin/sh
for argument in "$@"; do remote="$argument"; done
case "$remote" in
  *"'mimux' 'terminal' 'panes' '--json'"*) printf '[]' ;;
  *"'mimux' 'forward' 'read-file'"*)
    cat > "$(dirname "$0")/forwarded-read-file"
    cat "$(dirname "$0")/reply-read-file" ;;
  *) exit 255 ;;
esac
"#;

/// A server configured with the host `notebook`, which answers reads through [`READ_FILE_SSH`].
fn remote_server() -> (tempfile::TempDir, Server) {
    let executables = tempfile::tempdir().unwrap();
    write_executable(executables.path(), "tmux", "#!/bin/sh\nexit 0\n");
    write_executable(executables.path(), "ssh", READ_FILE_SSH);
    let server = Server::start(executables.path(), "[remote]\nhosts = [\"notebook\"]\n");
    (executables, server)
}

fn reply_to_read(executables: &Path, reply: Result<pb::ReadFileResponse, &tonic::Status>) {
    let reply = encode_host_forward_reply(reply.map(|response| response.encode_to_vec()));
    std::fs::write(executables.join("reply-read-file"), reply).unwrap();
}

fn notebook() -> RemoteHost {
    RemoteHost::try_new("notebook".to_owned()).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn another_hosts_file_arrives_whole_as_a_local_copy() {
    let (executables, server) = remote_server();
    let copies = tempfile::tempdir().unwrap();
    let bytes = b"%PDF-1.7 invented report".to_vec();
    reply_to_read(
        executables.path(),
        Ok(pb::ReadFileResponse {
            content_type: "application/pdf".to_owned(),
            data: bytes.clone(),
            data_kind: pb::ReadFileDataKind::Whole.into(),
            size_bytes: Some(u64::try_from(bytes.len()).unwrap()),
            ..pb::ReadFileResponse::default()
        }),
    );
    let files = SessionFiles::new(server.client().await, tokio::runtime::Handle::current());
    let path = AbsoluteFilePath::try_new("/srv/notes/report.pdf".to_owned()).unwrap();

    let copy = files
        .copy_from_host(
            notebook(),
            path,
            None,
            RemoteFileCopies::new(copies.path().to_owned()),
        )
        .await
        .unwrap();

    assert!(copy.starts_with(copies.path()), "{}", copy.display());
    assert_eq!(copy.file_name().unwrap(), "report.pdf");
    assert_eq!(std::fs::read(&copy).unwrap(), bytes);
    let forwarded = std::fs::read(executables.path().join("forwarded-read-file")).unwrap();
    assert_eq!(
        pb::ReadFileRequest::decode(forwarded.as_slice()).unwrap(),
        pb::ReadFileRequest {
            path: "/srv/notes/report.pdf".to_owned(),
            host: None,
            preview: None,
            version_known: None,
        }
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn copies_fail_with_the_hosts_reasons_and_refuse_partial_files() {
    let (executables, server) = remote_server();
    let copies = tempfile::tempdir().unwrap();
    let files = SessionFiles::new(server.client().await, tokio::runtime::Handle::current());
    let copy = || {
        files.copy_from_host(
            notebook(),
            AbsoluteFilePath::try_new("/srv/notes/long.log".to_owned()).unwrap(),
            Some(4),
            RemoteFileCopies::new(copies.path().to_owned()),
        )
    };
    let missing = tonic::Status::with_details(
        tonic::Code::NotFound,
        "no such file",
        pb::ErrorDetail {
            reason: pb::ErrorReason::NotFound.into(),
            ..pb::ErrorDetail::default()
        }
        .encode_to_vec()
        .into(),
    );
    reply_to_read(executables.path(), Err(&missing));

    let error = copy().await.unwrap_err();

    assert!(
        matches!(error, CopyHostFileError::Read(ReadFileError::NotFound)),
        "{error:?}"
    );

    reply_to_read(
        executables.path(),
        Ok(pb::ReadFileResponse {
            content_type: "text/plain".to_owned(),
            data: b"star".to_vec(),
            data_kind: pb::ReadFileDataKind::Start.into(),
            ..pb::ReadFileResponse::default()
        }),
    );

    let error = copy().await.unwrap_err();

    assert!(matches!(error, CopyHostFileError::Partial), "{error:?}");
    assert_eq!(std::fs::read_dir(copies.path()).unwrap().count(), 0);
}
