//! Terminal diff pages read through gtl-client from the git module.

use std::fmt::Write as _;

use gtl_infra::testing::TestRepository;
use gtl_server::ServerHarness;
use gtl_wire::terminal_diff::TerminalChanges;

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "one session's journey from bounded pages through search and copy"
)]
async fn terminal_pages_bound_initial_content_and_read_immutable_source_on_demand() -> TestResult {
    use gtl_wire::{
        diff_target::DiffTarget,
        terminal_diff::{
            BATCH_ROWS_MAX, ReadTerminalDiff,
            pages::{RowAnchor, RowWindow},
        },
    };
    let data = tempfile::tempdir()?;
    let repository = TestRepository::new();
    let mut original = String::new();
    for line in 1..=200 {
        writeln!(original, "// context {line}")?;
    }
    repository.write("a.rs", &original);
    repository.commit_all("Initial source");
    repository.write(
        "a.rs",
        original.replace("// context 100", "pub fn changed() {}"),
    );
    let mut large = String::new();
    for line in 1..=20_000 {
        writeln!(large, "source {line:05} café")?;
    }
    repository.write("z.txt", &large);
    let server = ServerHarness::start(data.path(), None).await?;
    let endpoint = mimux_local_transport::LocalEndpoint::from_root(data.path().join("runtime"))?;
    let client = gtl_client::GtlClient::connect(&endpoint).await?;
    let request = ReadTerminalDiff::Repository {
        working_directory: repository.path().into(),
        target: DiffTarget::Base(gtl_models::git::GitRevision::head()),
        changes: TerminalChanges::Comparison,
    };
    let mut opened = client
        .open_terminal_pages(&request, false, false, None)
        .await?;
    assert!(
        opened
            .manifest
            .summary()
            .files()
            .iter()
            .all(|file| file.compact.is_empty() && file.full.is_empty())
    );
    assert_eq!(
        opened
            .initial
            .iter()
            .map(|(_, rows)| rows.len())
            .sum::<usize>(),
        BATCH_ROWS_MAX
    );
    assert!(opened.manifest.layouts()[0].rows() < 30);
    let last = opened.manifest.layouts()[1].rows() - 1;
    repository.write("z.txt", large.replace("source 20000", "replacement 20000"));
    let rows = opened.session.rows(RowWindow::try_new(1, last, 1)?).await?;
    assert_eq!(rows[0].text, "source 20000 café");
    assert_eq!(opened.session.search("SOURCE 20000 CAFÉ").await?[1], [last]);
    assert!(
        opened
            .session
            .search("replacement")
            .await?
            .iter()
            .all(Vec::is_empty)
    );
    let anchor = RowAnchor {
        path: "a.rs".into(),
        old_line_number: None,
        new_line_number: Some(100),
    };
    let full = client
        .open_terminal_pages(&request, true, false, Some(anchor))
        .await?;
    assert!(full.manifest.layouts()[0].rows() > 200);
    let (_, row) = full.position.ok_or("missing context anchor")?;
    assert!(full.initial.iter().any(|(window, rows)| {
        window.file() == 0
            && row >= window.start()
            && rows
                .get(row - window.start())
                .is_some_and(|row| row.text == "pub fn changed() {}")
    }));
    let selected = gtl_wire::terminal_diff::pages::CopySelection::try_new(
        vec![1],
        gtl_wire::terminal_diff::pages::TextPosition {
            row: Some(last - 2),
            byte: 7,
        },
        gtl_wire::terminal_diff::pages::TextPosition {
            row: Some(last),
            byte: 12,
        },
    )?;
    assert_eq!(
        opened.session.copy(&selected).await?,
        "19998 café\nsource 19999 café\nsource 20000"
    );
    let oversized = gtl_wire::terminal_diff::pages::CopySelection::try_new(
        vec![1],
        gtl_wire::terminal_diff::pages::TextPosition { row: None, byte: 0 },
        gtl_wire::terminal_diff::pages::TextPosition {
            row: Some(last),
            byte: 12,
        },
    )?;
    assert!(matches!(
        opened.session.copy(&oversized).await,
        Err(gtl_client::terminal_diff::TerminalDiffError::SelectionTooLarge)
    ));
    assert_eq!(
        opened.session.rows(RowWindow::try_new(1, last, 1)?).await?[0].text,
        "source 20000 café"
    );
    let mut fresh = client
        .open_terminal_pages(&request, false, false, None)
        .await?;
    assert_eq!(fresh.session.search("replacement").await?[1], [last]);
    drop((opened, full, fresh));
    server.stop().await?;
    Ok(())
}

#[tokio::test]
async fn terminal_pages_open_many_files_without_exhausting_transport_framing() -> TestResult {
    use gtl_wire::terminal_diff::{ReadTerminalDiff, pages::RowWindow};

    let data = tempfile::tempdir()?;
    let repository = TestRepository::new();
    repository.commit_all("Initial source");
    for file in 0..1500 {
        repository.write(&format!("file_{file:04}.txt"), format!("source {file}\n"));
    }
    let server = ServerHarness::start(data.path(), None).await?;
    let endpoint = mimux_local_transport::LocalEndpoint::from_root(data.path().join("runtime"))?;
    let client = gtl_client::GtlClient::connect(&endpoint).await?;
    let mut opened = client
        .open_terminal_pages(
            &ReadTerminalDiff::Repository {
                working_directory: repository.path().into(),
                target: gtl_wire::diff_target::DiffTarget::Base(
                    gtl_models::git::GitRevision::head(),
                ),
                changes: TerminalChanges::Comparison,
            },
            false,
            false,
            None,
        )
        .await?;
    assert_eq!(opened.manifest.summary().files().len(), 1500);
    let matches = opened.session.search("source").await?;
    assert!(matches.iter().all(|rows| rows.len() == 1));
    let last = opened.manifest.layouts()[1499].rows() - 1;
    assert_eq!(
        opened
            .session
            .rows(RowWindow::try_new(1499, last, 1)?)
            .await?[0]
            .text,
        "source 1499"
    );
    drop(opened);
    server.stop().await?;
    Ok(())
}
