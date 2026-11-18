use std::fmt::Write as _;

use gtl_infra::testing::TestRepository;
use gtl_models::failure::{Failure, RepositoryFailure};
use gtl_wire::{
    proto::terminal_diff::SnapshotDecoder,
    terminal_diff::{ROW_BYTES_MAX, RowKind, TerminalChanges},
    v1::{
        self, terminal_changes::Shown, terminal_diff_service_client::TerminalDiffServiceClient,
        viewer_service_client::ViewerServiceClient,
    },
    viewer::{ViewerFileStatus, ViewerSyntaxClass},
};
use serial_test::serial;

use super::{ServerHarness, TestResult};

#[tokio::test]
#[serial(server_tracing)]
async fn terminal_snapshot_preserves_file_status_without_using_line_counts() -> TestResult {
    let data = tempfile::tempdir()?;
    let repository = TestRepository::new();
    repository.write("modified.txt", "before\n");
    repository.write("deleted.txt", "obsolete contents\n");
    repository.write("old.txt", "rename without changing contents\n");
    repository.commit_all("Base files");
    repository.write("modified.txt", "after\n");
    repository.git(&["rm", "deleted.txt"]);
    repository.git(&["mv", "old.txt", "renamed.txt"]);
    repository.write("added.txt", "");
    let server = ServerHarness::start(data.path(), None).await?;
    let mut client = TerminalDiffServiceClient::new(server.native_channel());

    let snapshot = read_snapshot(
        &mut client,
        v1::ReadTerminalDiffRequest {
            working_directory: repository.path().to_string_lossy().into_owned(),
            target: Some(v1::DiffTarget {
                selection: Some(v1::diff_target::Selection::BaseRevision("HEAD".into())),
            }),
            ..Default::default()
        },
    )
    .await?;

    assert_eq!(
        snapshot
            .files()
            .iter()
            .map(|file| (file.path.as_str(), file.status, file.added, file.removed))
            .collect::<Vec<_>>(),
        [
            ("added.txt", ViewerFileStatus::Added, 0, 0),
            ("deleted.txt", ViewerFileStatus::Deleted, 0, 1),
            ("modified.txt", ViewerFileStatus::Modified, 1, 1),
            ("renamed.txt", ViewerFileStatus::Renamed, 0, 0),
        ]
    );
    server.stop().await?;
    Ok(())
}

#[tokio::test]
#[serial(server_tracing)]
async fn terminal_snapshot_captures_context_without_desktop_state_and_validates_requests()
-> TestResult {
    let data = tempfile::tempdir()?;
    let repository = TestRepository::new();
    let mut original = String::new();
    for number in 1..=50 {
        writeln!(original, "context {number}")?;
    }
    repository.write("code.rs", &original);
    repository.commit_all("Initial code");
    repository.write("code.rs", original.replace("context 30", "changed thirty"));
    repository.write("untracked.txt", "untracked content\n");
    repository.write("syntax.rs", "pub fn café() { let name = \"α\"; } // note\n");
    let server = ServerHarness::start(data.path(), None).await?;
    let mut client = TerminalDiffServiceClient::new(server.native_channel());
    let mut viewer = ViewerServiceClient::new(server.native_channel());
    let before = viewer
        .get_viewer_shell(v1::GetViewerShellRequest {})
        .await?
        .into_inner();
    let request = || v1::ReadTerminalDiffRequest {
        working_directory: repository.path().to_string_lossy().into_owned(),
        target: Some(v1::DiffTarget {
            selection: Some(v1::diff_target::Selection::BaseRevision("HEAD".into())),
        }),
        text: None,
        changes: None,
    };
    let mut stream = client.read_terminal_diff(request()).await?.into_inner();
    let mut decoder = SnapshotDecoder::default();
    while let Some(event) = stream.message().await? {
        decoder.accept(event)?;
    }
    let snapshot = decoder.finish()?;
    let syntax = snapshot
        .files()
        .iter()
        .find(|file| file.path == "syntax.rs")
        .ok_or("syntax diff")?;
    let added = syntax
        .compact
        .iter()
        .find(|row| row.kind == RowKind::Added)
        .ok_or("syntax source")?;
    for (text, class) in [
        ("pub", ViewerSyntaxClass::Keyword),
        ("café", ViewerSyntaxClass::Function),
        ("\"α\"", ViewerSyntaxClass::String),
        ("// note", ViewerSyntaxClass::Comment),
    ] {
        assert!(added.syntax.iter().any(|span| {
            span.syntax_class == Some(class)
                && span
                    .text(&added.text)
                    .is_some_and(|value| value.contains(text))
        }));
    }
    let code = snapshot
        .files()
        .iter()
        .find(|file| file.path == "code.rs")
        .ok_or("code diff")?;
    assert!(code.compact.iter().any(|row| row.kind == RowKind::Added
        && row.text == "changed thirty"
        && row.new_line_number == Some(30)));
    assert!(!code.compact.iter().any(|row| row.text == "context 1"));
    assert!(code.full.iter().any(|row| row.text == "context 1"));
    assert!(
        snapshot
            .files()
            .iter()
            .any(|file| file.path == "untracked.txt")
    );
    assert_eq!(
        before,
        viewer
            .get_viewer_shell(v1::GetViewerShellRequest {})
            .await?
            .into_inner()
    );
    assert_eq!(
        snapshot.checkout(),
        Some(&gtl_wire::terminal_diff::TerminalCheckout {
            repository: repository.root(),
            branch: repository
                .git(&["symbolic-ref", "--short", "HEAD"])
                .try_into()?,
        })
    );
    repository.git(&["checkout", "-q", "--detach"]);
    assert_eq!(
        read_snapshot(&mut client, request()).await?.checkout(),
        None
    );
    assert_eq!(
        client
            .read_terminal_diff(v1::ReadTerminalDiffRequest {
                working_directory: "relative".into(),
                ..request()
            })
            .await
            .unwrap_err()
            .code(),
        tonic::Code::InvalidArgument
    );
    let outside = tempfile::tempdir()?;
    let outside_request = v1::ReadTerminalDiffRequest {
        working_directory: outside.path().to_string_lossy().into_owned(),
        ..request()
    };
    let outside_status = match client.read_terminal_diff(outside_request).await {
        Err(status) => status,
        Ok(response) => response
            .into_inner()
            .message()
            .await
            .err()
            .ok_or("a snapshot outside a repository")?,
    };
    assert!(matches!(
        gtl_wire::proto::failure::decode_status(&outside_status),
        gtl_wire::proto::failure::StatusFailure::Decoded(Failure::Repository(
            RepositoryFailure::NotARepository { .. }
        ))
    ));
    repository.write("untracked.txt", "x".repeat(ROW_BYTES_MAX + 1));
    let mut stream = client.read_terminal_diff(request()).await?.into_inner();
    assert_eq!(
        stream.message().await.unwrap_err().code(),
        tonic::Code::ResourceExhausted
    );
    server.stop().await?;
    Ok(())
}

async fn read_snapshot(
    client: &mut TerminalDiffServiceClient<tonic::transport::Channel>,
    request: v1::ReadTerminalDiffRequest,
) -> TestResult<gtl_wire::terminal_diff::TerminalDiff> {
    let mut stream = client.read_terminal_diff(request).await?.into_inner();
    let mut decoder = SnapshotDecoder::default();
    while let Some(event) = stream.message().await? {
        decoder.accept(event)?;
    }
    Ok(decoder.finish()?)
}

#[tokio::test]
#[serial(server_tracing)]
async fn terminal_snapshot_lists_commits_and_shows_a_selected_commit_or_uncommitted_changes()
-> TestResult {
    let data = tempfile::tempdir()?;
    let repository = TestRepository::new();
    repository.write("base.txt", "base\n");
    repository.commit_all("Base");
    repository.write("first.txt", "first\n");
    let first = repository.commit_all("Add first");
    repository.write("second.txt", "second\n");
    let second = repository.commit_all("Add second\n\nWith a body.");
    let server = ServerHarness::start(data.path(), None).await?;
    let mut client = TerminalDiffServiceClient::new(server.native_channel());
    let showing = |shown: Option<Shown>| v1::ReadTerminalDiffRequest {
        working_directory: repository.path().to_string_lossy().into_owned(),
        target: Some(v1::DiffTarget {
            selection: Some(v1::diff_target::Selection::LastCommitCount(2)),
        }),
        text: None,
        changes: shown.map(|shown| v1::TerminalChanges { shown: Some(shown) }),
    };
    let request =
        |selected_commit: Option<&str>| showing(selected_commit.map(|id| Shown::Commit(id.into())));
    let paths = |snapshot: &gtl_wire::terminal_diff::TerminalDiff| {
        snapshot
            .files()
            .iter()
            .map(|file| file.path.clone())
            .collect::<Vec<_>>()
    };

    let range = read_snapshot(&mut client, request(None)).await?;
    let listed = range
        .commits()
        .list()
        .iter()
        .map(|commit| (commit.id.to_string(), commit.subject.clone()))
        .collect::<Vec<_>>();
    assert_eq!(
        listed,
        [
            (second.clone(), "Add second".to_owned()),
            (first.clone(), "Add first".to_owned())
        ]
    );
    assert_eq!(range.commits().list()[0].body.trim_end(), "With a body.");
    assert_eq!(range.commits().shown(), &TerminalChanges::Comparison);
    assert_eq!(paths(&range), ["first.txt", "second.txt"]);

    let selected = read_snapshot(&mut client, request(Some(&first))).await?;
    assert_eq!(selected.commits().list(), range.commits().list());
    assert_eq!(
        selected.commits().shown().commit().map(ToString::to_string),
        Some(first.clone())
    );
    assert_eq!(paths(&selected), ["first.txt"]);
    assert!(
        selected
            .title()
            .ends_with(&format!("commit {}", &first[..10]))
    );
    assert!(
        selected.files()[0]
            .rows(true)
            .iter()
            .any(|row| row.text == "first")
    );

    let unlisted = read_snapshot(&mut client, request(Some(&"f".repeat(40)))).await?;
    assert_eq!(unlisted.commits().shown(), &TerminalChanges::Comparison);
    assert_eq!(paths(&unlisted), paths(&range));
    assert!(
        unlisted
            .notes()
            .iter()
            .any(|note| note.contains("no longer in this comparison"))
    );
    assert_eq!(
        client
            .read_terminal_diff(request(Some("HEAD")))
            .await
            .err()
            .map(|status| status.code()),
        Some(tonic::Code::InvalidArgument)
    );

    repository.write("second.txt", "second edited\n");
    repository.write("draft.txt", "draft\n");
    let uncommitted =
        read_snapshot(&mut client, showing(Some(Shown::Uncommitted(v1::Empty {})))).await?;
    assert_eq!(uncommitted.commits().list(), range.commits().list());
    assert_eq!(uncommitted.commits().shown(), &TerminalChanges::Uncommitted);
    assert_eq!(paths(&uncommitted), ["draft.txt", "second.txt"]);
    assert!(uncommitted.title().ends_with("uncommitted changes"));
    assert!(
        uncommitted.files()[1]
            .rows(false)
            .iter()
            .any(|row| row.kind == RowKind::Added && row.text == "second edited")
    );
    assert_eq!(
        client
            .read_terminal_diff(v1::ReadTerminalDiffRequest {
                changes: Some(v1::TerminalChanges { shown: None }),
                ..request(None)
            })
            .await
            .err()
            .map(|status| status.code()),
        Some(tonic::Code::InvalidArgument)
    );
    server.stop().await?;
    Ok(())
}

#[tokio::test]
#[serial(server_tracing)]
async fn terminal_snapshot_reads_stored_text() -> TestResult {
    let data = tempfile::tempdir()?;
    let server = ServerHarness::start(data.path(), None).await?;
    let mut diffs = v1::diff_service_client::DiffServiceClient::new(server.native_channel());
    let mut client = TerminalDiffServiceClient::new(server.native_channel());
    let text = "preamble\ndiff --git a/notes.md b/notes.md\n--- a/notes.md\n+++ b/notes.md\n@@ -1 +1 @@\n-draft\n+final\n";
    let chunks = text
        .as_bytes()
        .chunks(16)
        .map(|chunk| v1::StoreDiffTextRequest {
            chunk: chunk.to_vec(),
        })
        .collect::<Vec<_>>();
    let text_id = diffs
        .store_diff_text(tokio_stream::iter(chunks))
        .await?
        .into_inner()
        .text_id;
    let request = || v1::ReadTerminalDiffRequest {
        working_directory: String::new(),
        target: None,
        text: Some(v1::TerminalTextDiff {
            text_id: text_id.clone(),
            label: "review.diff".into(),
        }),
        changes: None,
    };

    let snapshot = read_snapshot(&mut client, request()).await?;

    assert_eq!(snapshot.title(), "review.diff · 1 file(s)");
    assert_eq!(snapshot.checkout(), None);
    let [file] = snapshot.files() else {
        return Err("expected one file".into());
    };
    assert_eq!(file.path, "notes.md");
    assert!(
        file.compact
            .iter()
            .any(|row| row.kind == RowKind::Added && row.text == "final")
    );
    let mut mixed = request();
    mixed.working_directory = data.path().to_string_lossy().into_owned();
    assert_eq!(
        client
            .read_terminal_diff(mixed)
            .await
            .err()
            .map(|status| status.code()),
        Some(tonic::Code::InvalidArgument)
    );
    for shown in [
        Shown::Commit("a".repeat(40)),
        Shown::Uncommitted(v1::Empty {}),
    ] {
        let mut showing = request();
        showing.changes = Some(v1::TerminalChanges { shown: Some(shown) });
        assert_eq!(
            client
                .read_terminal_diff(showing)
                .await
                .err()
                .map(|status| status.code()),
            Some(tonic::Code::InvalidArgument)
        );
    }
    let mut missing = request();
    if let Some(text) = &mut missing.text {
        text.text_id = "0".repeat(64);
    }
    let error = read_snapshot(&mut client, missing)
        .await
        .err()
        .ok_or("expected missing text")?;
    assert!(error.to_string().contains("no longer stored"), "{error}");
    Ok(())
}

#[tokio::test]
#[serial(server_tracing)]
async fn terminal_pages_reject_invalid_sequences_and_release_readers_on_disconnect() -> TestResult {
    use gtl_wire::v1::{read_terminal_pages_request, read_terminal_pages_response};
    let data = tempfile::tempdir()?;
    let repository = TestRepository::new();
    repository.write("code.txt", "before\n");
    repository.commit_all("Initial source");
    repository.write("code.txt", "after\n");
    let server = ServerHarness::start(data.path(), None).await?;
    let open = || v1::ReadTerminalPagesRequest {
        sequence: 0,
        request: Some(read_terminal_pages_request::Request::Open(
            v1::TerminalPagesOpen {
                comparison: Some(v1::ReadTerminalDiffRequest {
                    working_directory: repository.path().to_string_lossy().into_owned(),
                    target: Some(v1::DiffTarget {
                        selection: Some(v1::diff_target::Selection::BaseRevision("HEAD".into())),
                    }),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )),
    };
    let mut client = TerminalDiffServiceClient::new(server.native_channel());
    for invalid in [
        v1::ReadTerminalPagesRequest {
            sequence: 2,
            request: Some(read_terminal_pages_request::Request::Search("after".into())),
        },
        v1::ReadTerminalPagesRequest {
            sequence: 1,
            request: Some(read_terminal_pages_request::Request::Rows(
                v1::TerminalRowWindow {
                    file: 0,
                    start: 0,
                    count: 129,
                },
            )),
        },
        v1::ReadTerminalPagesRequest {
            sequence: 1,
            request: open().request,
        },
    ] {
        let mut stream = client
            .read_terminal_pages(tokio_stream::iter([open(), invalid]))
            .await?
            .into_inner();
        while let Some(response) = stream.message().await? {
            if matches!(
                response.event,
                Some(read_terminal_pages_response::Event::Completed(_))
            ) {
                break;
            }
        }
        let error = stream.message().await.unwrap_err();
        assert_eq!(error.code(), tonic::Code::InvalidArgument);
    }
    let mut readers = Vec::new();
    for _ in 0..gtl_wire::terminal_diff::pages::SESSION_COUNT_MAX {
        let (sender, receiver) = tokio::sync::mpsc::channel(1);
        sender.send(open()).await?;
        let mut stream = client
            .read_terminal_pages(tokio_stream::wrappers::ReceiverStream::new(receiver))
            .await?
            .into_inner();
        while let Some(response) = stream.message().await? {
            if matches!(
                response.event,
                Some(read_terminal_pages_response::Event::Completed(_))
            ) {
                break;
            }
        }
        readers.push((sender, stream));
    }
    assert!(
        client
            .read_terminal_pages(tokio_stream::iter([open()]))
            .await
            .is_err()
    );
    drop(readers);
    server.stop().await?;
    Ok(())
}
