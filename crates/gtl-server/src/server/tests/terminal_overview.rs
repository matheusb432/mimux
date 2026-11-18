use std::fmt::Write as _;

use gtl_application::ports::ExtensionFilterWriter as _;
use gtl_infra::{app_state::SqliteAppState, testing::TestRepository};
use gtl_models::diffs::{ExtensionFilter, ExtensionFilterMode, FileExtensions};
use gtl_wire::{
    proto::terminal_diff::{SnapshotDecoder, overview::decode_overview},
    terminal_diff::{
        TerminalDiff,
        overview::{
            TerminalFileChange, TerminalFileChangeKind, TerminalFileChanges, TerminalLineChanges,
            TerminalOverview, TerminalWorkingTree,
        },
    },
    v1::{self, terminal_changes::Shown, terminal_diff_service_client::TerminalDiffServiceClient},
    viewer::ViewerFileStatus,
};
use serial_test::serial;
use tonic::transport::Channel;

use super::{ServerHarness, TestResult};

type Client = TerminalDiffServiceClient<Channel>;
type FileStats = Vec<(String, ViewerFileStatus, u64, u64)>;

fn numbered(prefix: &str, count: usize) -> String {
    let mut text = String::new();
    for number in 1..=count {
        let _ = writeln!(text, "{prefix} {number}");
    }
    text
}

fn target() -> v1::DiffTarget {
    v1::DiffTarget {
        selection: Some(v1::diff_target::Selection::Unpushed(v1::Empty {})),
    }
}

async fn overview(
    client: &mut Client,
    repository: &TestRepository,
) -> TestResult<TerminalOverview> {
    let response = client
        .read_terminal_overview(v1::ReadTerminalOverviewRequest {
            working_directory: repository.path().to_string_lossy().into_owned(),
            target: Some(target()),
        })
        .await?
        .into_inner();
    Ok(decode_overview(response)?)
}

async fn snapshot(
    client: &mut Client,
    repository: &TestRepository,
    shown: Option<Shown>,
) -> TestResult<TerminalDiff> {
    let mut stream = client
        .read_terminal_diff(v1::ReadTerminalDiffRequest {
            working_directory: repository.path().to_string_lossy().into_owned(),
            target: Some(target()),
            text: None,
            changes: shown.map(|shown| v1::TerminalChanges { shown: Some(shown) }),
        })
        .await?
        .into_inner();
    let mut decoder = SnapshotDecoder::default();
    while let Some(event) = stream.message().await? {
        decoder.accept(event)?;
    }
    Ok(decoder.finish()?)
}

fn paged_stats(snapshot: &TerminalDiff) -> FileStats {
    snapshot
        .files()
        .iter()
        .map(|file| (file.path.clone(), file.status, file.added, file.removed))
        .collect()
}

fn overview_stats(changes: &TerminalFileChanges) -> FileStats {
    assert!(!changes.is_truncated());
    let stats = changes
        .files()
        .iter()
        .map(|file| {
            (
                file.path.to_string_lossy().into_owned(),
                file.kind.status(),
                file.lines.added().value(),
                file.lines.removed().value(),
            )
        })
        .collect::<FileStats>();
    let totals = changes.totals();
    assert_eq!(totals.files.value(), stats.len() as u64);
    assert_eq!(
        totals.added.value(),
        stats.iter().map(|file| file.2).sum::<u64>()
    );
    assert_eq!(
        totals.removed.value(),
        stats.iter().map(|file| file.3).sum::<u64>()
    );
    stats
}

fn file<'changes>(
    changes: &'changes TerminalFileChanges,
    path: &str,
) -> TestResult<&'changes TerminalFileChange> {
    Ok(changes
        .files()
        .iter()
        .find(|file| file.path.to_str() == Some(path))
        .ok_or_else(|| format!("{path} is listed"))?)
}

/// The Terminal UI matches a push's project to its Overview sections through this root.
#[cfg(unix)]
#[tokio::test]
#[serial(server_tracing)]
async fn terminal_overview_reports_the_resolved_root_of_a_symlink_and_a_linked_worktree()
-> TestResult {
    let directory = tempfile::tempdir()?;
    let directory_path = std::fs::canonicalize(directory.path())?;
    let repository = TestRepository::init(directory_path.join("repository"));
    repository.write("base.txt", "base\n");
    repository.commit_all("Base");
    let link = directory_path.join("link");
    std::os::unix::fs::symlink(repository.path(), &link)?;
    let worktree = directory_path.join("worktree");
    repository.git(&[
        "worktree",
        "add",
        "-q",
        "-b",
        "linked",
        &worktree.to_string_lossy(),
    ]);
    let data = directory_path.join("data");
    std::fs::create_dir(&data)?;
    let server = ServerHarness::start(&data, None).await?;
    let mut client = TerminalDiffServiceClient::new(server.native_channel());

    for (working_directory, root) in [
        (link.as_path(), repository.path()),
        (repository.path(), repository.path()),
        (worktree.as_path(), worktree.as_path()),
    ] {
        let response = client
            .read_terminal_overview(v1::ReadTerminalOverviewRequest {
                working_directory: working_directory.to_string_lossy().into_owned(),
                target: Some(target()),
            })
            .await?
            .into_inner();
        let checkout = decode_overview(response)?
            .into_parts()
            .checkout
            .ok_or("the read reports its checkout")?;
        assert_eq!(checkout.repository.as_ref(), root, "{working_directory:?}");
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
#[serial(server_tracing)]
async fn terminal_overview_counts_what_the_paged_diff_shows_for_every_scope() -> TestResult {
    let directory = tempfile::tempdir()?;
    let directory_path = std::fs::canonicalize(directory.path())?;
    let repository = TestRepository::init(directory_path.join("repository"));
    repository.write("src/keep.rs", numbered("line", 20));
    repository.write("old.txt", numbered("moved", 12));
    repository.write("notes.md", numbered("note", 3));
    repository.write("Cargo.lock", "version = 1\n");
    repository.write("image.bin", [0_u8, 1, 2, 3, 0, 255]);
    repository.commit_all("Base");
    let _origin = repository.add_bare_origin(directory_path.join("origin.git"));

    repository.write(
        "src/keep.rs",
        numbered("line", 20).replace("line 3\n", "changed 3\nadded 3\n") + "appended\n",
    );
    repository.git(&["mv", "old.txt", "src/new.txt"]);
    repository.write(
        "src/new.txt",
        numbered("moved", 12).replace("moved 12\n", "edited 12\n"),
    );
    repository.write("Cargo.lock", "version = 2\n");
    repository.write("image.bin", [0_u8, 9, 9, 9, 0, 255]);
    let renamed = repository.commit_all("Edit and rename\n\nWith a body.");
    repository.git(&["checkout", "-q", "-b", "side"]);
    repository.write("side.rs", numbered("side", 4));
    repository.commit_all("Side work");
    repository.git(&["checkout", "-q", "main"]);
    repository.write("src/keep.rs", numbered("line", 20) + "appended\nmain\n");
    repository.commit_all("Main work");
    repository.git(&["merge", "-q", "--no-ff", "side", "-m", "Merge side"]);
    repository.git(&["rm", "-q", "notes.md"]);
    repository.write("empty.txt", "");
    repository.commit_all("Delete notes");

    repository.write("src/keep.rs", numbered("line", 21));
    repository.write("src/new.txt", numbered("moved", 2));
    repository.git(&["add", "src/new.txt"]);
    repository.write("draft.rs", numbered("draft", 5));
    repository.write("Cargo.lock", "version = 3\n");

    let data = directory_path.join("data");
    std::fs::create_dir(&data)?;
    SqliteAppState::open_for_test(&data)
        .await?
        .save_extension_filter(
            &repository.root(),
            &ExtensionFilter::new(ExtensionFilterMode::Hide, FileExtensions::new(["lock"])),
        )?;
    let server = ServerHarness::start(&data, None).await?;
    let mut client = TerminalDiffServiceClient::new(server.native_channel());

    let overview = overview(&mut client, &repository).await?;
    let comparison = snapshot(&mut client, &repository, None).await?;
    assert_eq!(overview.title(), comparison.title());
    assert_eq!(overview.notes(), comparison.notes());
    assert!(
        overview
            .notes()
            .iter()
            .any(|note| note.contains("hidden by the saved extension filter"))
    );
    assert_eq!(overview.checkout(), comparison.checkout());
    assert_eq!(overview_stats(overview.changes()), paged_stats(&comparison));
    assert_eq!(
        file(overview.changes(), "src/new.txt")?.kind,
        TerminalFileChangeKind::Renamed {
            from: std::path::PathBuf::from("old.txt").try_into()?
        }
    );
    assert_eq!(
        file(overview.changes(), "image.bin")?.lines,
        TerminalLineChanges::Binary
    );
    assert!(
        overview
            .changes()
            .files()
            .iter()
            .all(|file| file.path.to_str() != Some("Cargo.lock"))
    );

    let commits = overview.commits();
    assert!(!commits.is_truncated());
    assert_eq!(commits.count().into_inner(), 5);
    assert_eq!(
        commits
            .listed()
            .iter()
            .map(|commit| commit.summary().clone())
            .collect::<Vec<_>>(),
        comparison.commits().list()
    );
    for commit in commits.listed() {
        let id = commit.summary().id.to_string();
        let shown = snapshot(&mut client, &repository, Some(Shown::Commit(id.clone()))).await?;
        assert_eq!(
            overview_stats(commit.changes()),
            paged_stats(&shown),
            "commit {id} {}",
            commit.summary().subject
        );
    }
    let merge = commits
        .listed()
        .iter()
        .find(|commit| commit.summary().is_merge)
        .ok_or("merge commit")?;
    assert_eq!(
        overview_stats(merge.changes()),
        [("side.rs".to_owned(), ViewerFileStatus::Added, 4, 0)]
    );
    let renamed = commits
        .listed()
        .iter()
        .find(|commit| commit.summary().id.to_string() == renamed)
        .ok_or("renaming commit")?;
    assert_eq!(renamed.changes().totals().files.value(), 3);

    let TerminalWorkingTree::Dirty(uncommitted) = overview.working_tree() else {
        return Err("the working tree is dirty".into());
    };
    let shown = snapshot(
        &mut client,
        &repository,
        Some(Shown::Uncommitted(v1::Empty {})),
    )
    .await?;
    assert_eq!(overview_stats(uncommitted), paged_stats(&shown));
    assert_eq!(
        overview_stats(uncommitted)
            .into_iter()
            .map(|file| file.0)
            .collect::<Vec<_>>(),
        ["src/keep.rs", "src/new.txt", "draft.rs"]
    );

    repository.commit_all("Commit the drafts");
    repository.write("Cargo.lock", "version = 4\n");
    repository.commit_all("Bump the lock");
    repository.write("Cargo.lock", "version = 5\n");
    let committed = self::overview(&mut client, &repository).await?;
    assert_eq!(committed.working_tree(), &TerminalWorkingTree::Clean);
    assert_eq!(committed.commits().count().into_inner(), 7);
    let hidden_only = &committed.commits().listed()[0];
    assert_eq!(hidden_only.summary().subject, "Bump the lock");
    assert_eq!(hidden_only.changes(), &TerminalFileChanges::default());
    assert_eq!(
        client
            .read_terminal_overview(v1::ReadTerminalOverviewRequest {
                working_directory: "relative".into(),
                target: Some(target()),
            })
            .await
            .err()
            .map(|status| status.code()),
        Some(tonic::Code::InvalidArgument)
    );
    server.stop().await?;
    Ok(())
}
