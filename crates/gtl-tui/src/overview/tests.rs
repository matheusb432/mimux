use gtl_models::{
    diffs::{CommitId, DiffLineCount, DiffTextId},
    git::{CommitCount, GitRevision},
    paths::RepositoryRelativePath,
    repository::PathCount,
    settings::DiffFilesSort,
    tui_keybindings::TuiKeybindings,
};
use gtl_wire::{
    diff_target::DiffTarget,
    terminal_diff::{
        ReadTerminalDiff, TerminalChanges, TerminalCheckout, TerminalCommits, TerminalDiff,
        overview::{
            ReadTerminalOverview, TerminalChangeTotals, TerminalFileChange, TerminalFileChangeKind,
            TerminalFileChanges, TerminalLineChanges, TerminalOverview, TerminalOverviewCommit,
            TerminalOverviewCommits, TerminalOverviewParts, TerminalWorkingTree,
        },
    },
    viewer::{
        ViewerCommitSummary, ViewerFileStatus, ViewerTheme,
        commit_search::ViewerCommitSearchResult, push::CreateViewerPush,
    },
};
use ratatui::{
    crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind},
    layout::Rect,
};
use unicode_width::UnicodeWidthStr as _;

use super::{
    DiffOpening, HistoryFilesRead, Overview, OverviewCommand, SectionRead, draw,
    rows::OverviewRow,
    section::{SectionContent, SectionSource},
};
use crate::{screen::Target, tests::rows, theme::ThemeStyles};

pub(crate) mod pending;

const REPOSITORY: &str = "/fixture/repositories/example-app";

fn id(seed: char) -> CommitId {
    seed.to_string().repeat(40).parse().unwrap()
}

fn summary(seed: char, subject: &str, body: &str) -> ViewerCommitSummary {
    ViewerCommitSummary {
        id: id(seed),
        subject: subject.into(),
        body: body.into(),
        committed_at: "2026-10-06T12:00:00-03:00".try_into().unwrap(),
        is_merge: false,
    }
}

fn file(path: &str, added: u64, removed: u64) -> TerminalFileChange {
    TerminalFileChange {
        path: RepositoryRelativePath::try_new(path.into()).unwrap(),
        kind: TerminalFileChangeKind::Modified,
        lines: TerminalLineChanges::Text {
            added: DiffLineCount::new(added),
            removed: DiffLineCount::new(removed),
        },
    }
}

/// Lists `files` with totals that count `unlisted` more files.
fn changes(files: Vec<TerminalFileChange>, unlisted: u64) -> TerminalFileChanges {
    let mut totals = TerminalChangeTotals::default();
    for file in &files {
        totals.add(file.lines);
    }
    totals.files = PathCount::new(totals.files.value() + unlisted);
    TerminalFileChanges::try_new(files, totals).unwrap()
}

fn commit(
    seed: char,
    subject: &str,
    body: &str,
    files: Vec<TerminalFileChange>,
) -> TerminalOverviewCommit {
    TerminalOverviewCommit::try_new(summary(seed, subject, body), changes(files, 0)).unwrap()
}

fn checkout() -> TerminalCheckout {
    TerminalCheckout {
        repository: std::path::PathBuf::from(REPOSITORY).try_into().unwrap(),
        branch: "feature".to_owned().try_into().unwrap(),
    }
}

fn overview(
    commits: Vec<TerminalOverviewCommit>,
    count: u64,
    working_tree: TerminalWorkingTree,
) -> TerminalOverview {
    TerminalOverview::try_new(TerminalOverviewParts {
        title: "example-app · feature · 2 unpushed commits".into(),
        notes: Vec::new(),
        checkout: Some(checkout()),
        commits: TerminalOverviewCommits::try_new(commits, CommitCount::new(count)).unwrap(),
        changes: changes(
            vec![file("src/parser.rs", 12, 3), file("docs/guide.md", 4, 0)],
            0,
        ),
        working_tree,
    })
    .unwrap()
}

fn pending() -> TerminalOverview {
    overview(
        vec![
            commit(
                'b',
                "Document the parser",
                "Explains the grammar.\n\nAnd its limits.\n\n",
                vec![file("docs/guide.md", 4, 0)],
            ),
            commit(
                'a',
                "Add the parser",
                "",
                vec![file("src/parser.rs", 12, 3)],
            ),
        ],
        2,
        TerminalWorkingTree::Dirty(changes(vec![file("notes/local.txt", 1, 0)], 0)),
    )
}

fn source(target: DiffTarget) -> SectionSource {
    SectionSource::Repository(ReadTerminalOverview {
        working_directory: REPOSITORY.into(),
        target,
    })
}

fn load(screen: &mut Overview, overview: TerminalOverview) {
    let read = screen.take_read_request().unwrap();
    let content = SectionContent::from_overview(overview, &read.source);
    screen.section_loaded(&read, Ok(content));
}

fn loaded(overview: TerminalOverview) -> Overview {
    let mut screen = Overview::comparison(source(DiffTarget::Unpushed), DiffFilesSort::Path);
    load(&mut screen, overview);
    screen
}

fn press(screen: &mut Overview, code: KeyCode) -> OverviewCommand {
    screen.key(
        KeyEvent::new(code, KeyModifiers::NONE),
        &TuiKeybindings::default(),
        "",
    )
}

fn type_text(screen: &mut Overview, text: &str) {
    for character in text.chars() {
        press(screen, KeyCode::Char(character));
    }
}

fn screen_rows(screen: &mut Overview, width: u16, height: u16) -> Vec<String> {
    let keybindings = TuiKeybindings::default();
    let theme = ThemeStyles::new(ViewerTheme::Dark, true);
    screen.prepare_frame(Rect::new(0, 0, width, height), &keybindings, &theme);
    rows(width, height, |frame| {
        draw(frame, screen, &theme, &keybindings, "");
    })
}

fn shown_paths(screen: &Overview) -> Vec<String> {
    screen
        .files
        .matches()
        .iter()
        .filter_map(|entry| screen.entry_file(screen.file_entries[*entry]))
        .map(|file| file.path.clone())
        .collect()
}

#[test]
fn rows_list_the_header_uncommitted_changes_commits_and_the_unlisted_count() {
    let screen = loaded(overview(
        pending().commits().listed().to_vec(),
        5,
        TerminalWorkingTree::Dirty(changes(vec![file("notes/local.txt", 1, 0)], 0)),
    ));
    assert_eq!(
        screen.rows,
        [
            OverviewRow::Header { section: 0 },
            OverviewRow::Uncommitted { section: 0 },
            OverviewRow::Commit {
                section: 0,
                commit: 0
            },
            OverviewRow::Commit {
                section: 0,
                commit: 1
            },
            OverviewRow::MoreCommits { section: 0 },
        ]
    );

    let mut uncommitted_comparison = Overview::comparison(
        source(DiffTarget::Base(GitRevision::head())),
        DiffFilesSort::Path,
    );
    load(&mut uncommitted_comparison, pending());
    assert!(
        !uncommitted_comparison
            .rows
            .contains(&OverviewRow::Uncommitted { section: 0 }),
        "the comparison already shows the uncommitted changes"
    );

    let mut empty = Overview::comparison(source(DiffTarget::Unpushed), DiffFilesSort::Path);
    let parts = TerminalOverviewParts {
        changes: TerminalFileChanges::default(),
        ..overview(Vec::new(), 0, TerminalWorkingTree::Clean).into_parts()
    };
    load(&mut empty, TerminalOverview::try_new(parts).unwrap());
    assert_eq!(
        empty.rows,
        [
            OverviewRow::Header { section: 0 },
            OverviewRow::Notice { section: 0 }
        ]
    );
    assert!(
        screen_rows(&mut empty, 120, 30)
            .join("\n")
            .contains("Nothing pending")
    );
}

#[test]
fn rows_render_wrapped_messages_stats_and_truncation_at_desktop_and_phone_widths() {
    let long_subject =
        "Teach the parser to recover from unterminated strings without losing the rest of the file";
    let mut screen = loaded(overview(
        vec![commit(
            'c',
            long_subject,
            "First body line.\n\nSecond paragraph.",
            vec![file("src/lexer.rs", 7, 2)],
        )],
        4745,
        TerminalWorkingTree::Clean,
    ));
    let desktop = screen_rows(&mut screen, 120, 30);
    let headings = desktop
        .iter()
        .find(|row| row.contains("FILES") && row.contains("COMMITS"))
        .unwrap();
    assert!(
        headings.find("FILES").unwrap() < headings.find("COMMITS").unwrap(),
        "files belong to the left of commits:\n{headings}"
    );
    let desktop = desktop.join("\n");
    for expected in [
        " OVERVIEW ",
        "example-app · feature · 4745 commits · 2 files +16 −3",
        "example-app · feature · 4745 commits · +16 −3",
        "+7 −2 · 1 file · cccccccccc 2026-10-06 12:00",
        "Second paragraph.",
        "… 4744 more commits not listed",
        "Enter Diff",
        "D All diffs",
        "r Refresh",
    ] {
        assert!(desktop.contains(expected), "{expected}\n{desktop}");
    }

    let phone = screen_rows(&mut screen, 45, 30);
    assert!(phone.iter().all(|row| row.width() == 45));
    let phone = phone.join("\n");
    assert!(phone.contains("Teach the parser to recover"), "{phone}");
    assert!(phone.contains("unterminated strings"), "{phone}");
    assert!(
        phone.contains("FILES 2/2"),
        "the files panel stacks below:\n{phone}"
    );
}

#[test]
fn the_files_panel_follows_the_highlighted_row() {
    let mut screen = loaded(pending());
    assert_eq!(shown_paths(&screen), ["src/parser.rs", "docs/guide.md"]);
    press(&mut screen, KeyCode::Char('j'));
    assert_eq!(shown_paths(&screen), ["notes/local.txt"]);
    press(&mut screen, KeyCode::Char('j'));
    assert_eq!(shown_paths(&screen), ["docs/guide.md"]);
    press(&mut screen, KeyCode::Char('j'));
    assert_eq!(shown_paths(&screen), ["src/parser.rs"]);

    press(&mut screen, KeyCode::Char('g'));
    press(&mut screen, KeyCode::Char('s'));
    assert_eq!(screen.files_sort(), DiffFilesSort::Changes);
    assert_eq!(shown_paths(&screen), ["src/parser.rs", "docs/guide.md"]);
    press(&mut screen, KeyCode::Char('h'));
    type_text(&mut screen, "/guide");
    assert_eq!(shown_paths(&screen), ["docs/guide.md"]);
    let rendered = screen_rows(&mut screen, 120, 30).join("\n");
    assert!(rendered.contains("FILES 1/2 · by changes"), "{rendered}");
}

#[test]
fn a_truncated_file_list_ends_with_the_unlisted_count() {
    let parts = TerminalOverviewParts {
        changes: changes(vec![file("src/parser.rs", 12, 3)], 41),
        ..pending().into_parts()
    };
    let mut screen = loaded(TerminalOverview::try_new(parts).unwrap());
    let rendered = screen_rows(&mut screen, 120, 30).join("\n");
    assert!(
        rendered.contains("… 41 more files not listed"),
        "{rendered}"
    );
    assert!(rendered.contains("FILES 1/42"), "{rendered}");
}

/// The diff's `{` and `}` visit files in the order the files panel lists them, under either sort.
#[test]
fn diff_file_steps_follow_the_files_panel_order() {
    use gtl_models::settings::TuiPreferences;
    use gtl_wire::terminal_diff::{File, Row, RowKind};

    use crate::{
        document::Document,
        input,
        pager::{ComparisonSource, Pager},
    };

    let lines = [
        ("src/a.rs", 1, 0),
        ("src/b.rs", 5, 5),
        ("src/c.rs", 5, 5),
        ("docs/d.md", 0, 20),
    ];
    let parts = TerminalOverviewParts {
        changes: changes(
            lines
                .iter()
                .map(|&(path, added, removed)| file(path, added, removed))
                .collect(),
            0,
        ),
        ..pending().into_parts()
    };
    let diff = || {
        let files = lines
            .iter()
            .map(|&(path, added, removed)| File {
                path: path.into(),
                status: ViewerFileStatus::Modified,
                added,
                removed,
                compact: vec![Row {
                    kind: RowKind::Context,
                    text: path.into(),
                    old_line_number: Some(1),
                    new_line_number: Some(1),
                    syntax: Vec::new(),
                }],
                full: Vec::new(),
            })
            .collect();
        Document::from(
            TerminalDiff::try_new(
                "example-app".into(),
                Vec::new(),
                None,
                TerminalCommits::default(),
                files,
            )
            .unwrap(),
        )
    };
    let mut screen = loaded(TerminalOverview::try_new(parts).unwrap());
    for sort in [DiffFilesSort::Path, DiffFilesSort::Changes] {
        screen.set_files_sort(sort);
        let panel = shown_paths(&screen);
        let mut pager = Pager::new(
            ThemeStyles::new(ViewerTheme::Dark, true),
            ComparisonSource::Repository,
            TuiKeybindings::default(),
        )
        .with_preferences(TuiPreferences {
            files_sort: sort,
            ..TuiPreferences::default()
        })
        .with_file(panel[0].clone());
        pager.replace(diff());
        let mut stepped = Vec::new();
        for _ in 0..panel.len() {
            let shown = pager.shown_file().unwrap().file;
            stepped.push(pager.document().file(shown).path.clone());
            let _ = input::handle(
                &mut pager,
                KeyEvent::new(KeyCode::Char('}'), KeyModifiers::NONE),
            );
        }
        assert_eq!(stepped, panel, "{sort:?}");
    }
    assert_eq!(
        shown_paths(&screen),
        ["docs/d.md", "src/b.rs", "src/c.rs", "src/a.rs"]
    );
}

#[test]
fn refreshing_keeps_the_highlighted_commit_or_its_place() {
    let mut screen = loaded(pending());
    for _ in 0..3 {
        press(&mut screen, KeyCode::Char('j'));
    }
    let commit_a = Some(super::rows::RowKey::Commit(
        source(DiffTarget::Unpushed),
        id('a'),
    ));
    assert_eq!(screen.row_key(), commit_a);
    assert!(matches!(
        press(&mut screen, KeyCode::Char('r')),
        OverviewCommand::Refresh
    ));
    screen.refresh();
    let read = screen.take_read_request().unwrap();
    assert!(
        screen.take_read_request().is_none(),
        "a section reads once at a time"
    );
    let mut newer = pending().commits().listed().to_vec();
    newer.insert(
        0,
        commit('c', "Newer work", "", vec![file("src/new.rs", 1, 0)]),
    );
    let content =
        SectionContent::from_overview(overview(newer, 3, TerminalWorkingTree::Clean), &read.source);
    screen.section_loaded(&read, Ok(content));
    assert_eq!(screen.row_key(), commit_a);
    assert_eq!(shown_paths(&screen), ["src/parser.rs"]);

    screen.refresh();
    let read = screen.take_read_request().unwrap();
    let content = SectionContent::from_overview(
        overview(Vec::new(), 0, TerminalWorkingTree::Clean),
        &read.source,
    );
    screen.section_loaded(&read, Ok(content));
    assert_eq!(screen.row(), Some(OverviewRow::Header { section: 0 }));

    let stale = SectionRead {
        id: read.id,
        source: source(DiffTarget::Last(1.try_into().unwrap())),
        comparison: source(DiffTarget::Last(1.try_into().unwrap())),
    };
    screen.section_loaded(&stale, Err("ignored".into()));
    assert!(
        screen.sections[0].content().is_some(),
        "a stale read is ignored"
    );
}

#[test]
fn push_targets_the_highlighted_commit_or_the_newest_one() {
    let keybindings = TuiKeybindings::default();
    let pushed = |screen: &Overview| match screen.push_request(&keybindings) {
        Ok(CreateViewerPush::Terminal {
            commit,
            checkout: pushed,
        }) => {
            assert_eq!(pushed, checkout());
            Ok(commit)
        }
        Ok(_) => Err("not a terminal push".to_owned()),
        Err(message) => Err(message),
    };
    let mut screen = loaded(pending());
    assert_eq!(pushed(&screen), Ok(id('b')));
    press(&mut screen, KeyCode::Char('j'));
    assert!(
        pushed(&screen)
            .unwrap_err()
            .contains("Uncommitted changes cannot push")
    );
    press(&mut screen, KeyCode::Char('j'));
    press(&mut screen, KeyCode::Char('j'));
    assert_eq!(pushed(&screen), Ok(id('a')));
    assert!(matches!(
        press(&mut screen, KeyCode::Char('p')),
        OverviewCommand::Push(CreateViewerPush::Terminal { commit, .. }) if commit == id('a')
    ));

    let detached = TerminalOverviewParts {
        checkout: None,
        ..pending().into_parts()
    };
    let screen = loaded(TerminalOverview::try_new(detached).unwrap());
    assert!(
        pushed(&screen)
            .unwrap_err()
            .contains("No branch is checked out")
    );

    let mut empty = loaded(overview(Vec::new(), 0, TerminalWorkingTree::Clean));
    assert!(matches!(
        press(&mut empty, KeyCode::Char('p')),
        OverviewCommand::None
    ));
    assert!(
        empty.status.contains("no commits to push"),
        "{}",
        empty.status
    );

    let mut text = text_overview();
    assert!(matches!(
        press(&mut text, KeyCode::Char('p')),
        OverviewCommand::None
    ));
    assert_eq!(text.status, "Text and remote diffs cannot push");
}

fn text_overview() -> Overview {
    let text = SectionSource::Text {
        text_id: DiffTextId::try_new("0".repeat(64)).unwrap(),
        label: "review.diff".into(),
    };
    let mut screen = Overview::comparison(text, DiffFilesSort::Path);
    let read = screen.take_read_request().unwrap();
    let summary = TerminalDiff::try_new(
        String::new(),
        Vec::new(),
        None,
        TerminalCommits::default(),
        vec![gtl_wire::terminal_diff::File {
            path: "plan.md".into(),
            status: ViewerFileStatus::Modified,
            added: 1,
            removed: 1,
            compact: Vec::new(),
            full: Vec::new(),
        }],
    )
    .unwrap();
    screen.section_loaded(&read, Ok(SectionContent::from_text(summary, "review.diff")));
    screen
}

#[test]
fn text_sections_list_the_manifest_files_without_commits() {
    let mut screen = text_overview();
    assert_eq!(
        screen.rows,
        [OverviewRow::Header { section: 0 }],
        "text has no commit rows"
    );
    let rendered = screen_rows(&mut screen, 120, 30).join("\n");
    assert!(
        rendered.contains("review.diff · 1 file +1 −1"),
        "{rendered}"
    );
    assert!(rendered.contains("M plan.md"), "{rendered}");
    assert!(matches!(
        press(&mut screen, KeyCode::Char('D')),
        OverviewCommand::OpenDiff(DiffOpening {
            request: ReadTerminalDiff::Text { .. },
            file: None,
            ..
        })
    ));
}

#[test]
fn enter_opens_the_rows_diff_at_the_highlighted_file_and_d_from_the_top() -> Result<(), &'static str>
{
    let mut screen = loaded(pending());
    for _ in 0..2 {
        press(&mut screen, KeyCode::Char('j'));
    }
    let commit_diff = ReadTerminalDiff::Repository {
        working_directory: REPOSITORY.into(),
        target: DiffTarget::Unpushed,
        changes: TerminalChanges::Commit(id('b')),
    };
    let OverviewCommand::OpenDiff(opening) = press(&mut screen, KeyCode::Enter) else {
        return Err("Enter on a commit opens its diff");
    };
    assert_eq!((opening.request, opening.file), (commit_diff.clone(), None));
    press(&mut screen, KeyCode::Left);
    let OverviewCommand::OpenDiff(opening) = press(&mut screen, KeyCode::Enter) else {
        return Err("Enter on a file opens its row's diff");
    };
    assert_eq!(
        (opening.request, opening.file.as_deref()),
        (commit_diff.clone(), Some("docs/guide.md"))
    );
    let OverviewCommand::OpenDiff(opening) = press(&mut screen, KeyCode::Char('D')) else {
        return Err("D opens every file");
    };
    assert_eq!((opening.request, opening.file), (commit_diff, None));
    press(&mut screen, KeyCode::Right);
    press(&mut screen, KeyCode::Char('k'));
    let OverviewCommand::OpenDiff(opening) = press(&mut screen, KeyCode::Char('D')) else {
        return Err("D opens the uncommitted changes");
    };
    assert_eq!(
        opening.request,
        source(DiffTarget::Unpushed).diff_request(TerminalChanges::Uncommitted)
    );
    Ok(())
}

#[test]
fn the_commits_filter_lists_only_matching_commits() {
    let mut screen = loaded(pending());
    type_text(&mut screen, "/parser");
    assert_eq!(
        screen.rows,
        [
            OverviewRow::Header { section: 0 },
            OverviewRow::Commit {
                section: 0,
                commit: 1
            },
            OverviewRow::Commit {
                section: 0,
                commit: 0
            },
        ]
    );
    let rendered = screen_rows(&mut screen, 120, 30).join("\n");
    assert!(rendered.contains("COMMITS 2/2"), "{rendered}");
}

#[test]
fn all_history_search_lists_results_and_reads_their_files_lazily() {
    let mut screen = loaded(pending());
    assert!(screen.commit_search_request().is_none());
    press(&mut screen, KeyCode::Char('H'));
    let request = screen.commit_search_request().unwrap();
    assert_eq!(request.query, "");
    assert!(
        screen_rows(&mut screen, 120, 30)
            .join("\n")
            .contains("Searching all commits…")
    );

    screen.commit_search_loaded(ViewerCommitSearchResult {
        commits: vec![summary('d', "Archived change", "")],
        total_matches: 1,
        branch: None,
    });
    assert_eq!(
        screen.rows,
        [OverviewRow::History {
            section: 0,
            result: 0
        }]
    );
    let read = screen.history_files_request().unwrap();
    assert_eq!(
        read,
        HistoryFilesRead {
            id: id('d'),
            request: ReadTerminalOverview {
                working_directory: REPOSITORY.into(),
                target: DiffTarget::Commit((&id('d')).into()),
            },
        }
    );
    let single = TerminalOverviewParts {
        changes: changes(vec![file("old/history.txt", 2, 0)], 0),
        ..overview(
            vec![commit(
                'd',
                "Archived change",
                "Full message body.",
                vec![file("old/history.txt", 2, 0)],
            )],
            1,
            TerminalWorkingTree::Clean,
        )
        .into_parts()
    };
    screen.history_files_loaded(read, Ok(TerminalOverview::try_new(single).unwrap()));
    assert!(screen.history_files_request().is_none(), "files read once");
    assert_eq!(shown_paths(&screen), ["old/history.txt"]);
    let rendered = screen_rows(&mut screen, 120, 30).join("\n");
    assert!(rendered.contains("COMMITS 1 · ALL"), "{rendered}");
    assert!(rendered.contains("Full message body."), "{rendered}");
    assert!(matches!(
        press(&mut screen, KeyCode::Char('D')),
        OverviewCommand::OpenDiff(DiffOpening {
            request: ReadTerminalDiff::Repository {
                target: DiffTarget::Commit(_),
                ..
            },
            ..
        })
    ));

    press(&mut screen, KeyCode::Char('H'));
    assert!(screen.commit_search_request().is_none());
    assert_eq!(screen.rows.len(), 4);
}

#[test]
fn clicking_a_row_highlights_it_and_clicking_it_again_opens_its_diff() {
    let mut screen = loaded(pending());
    screen_rows(&mut screen, 120, 30);
    let (area, target) = screen
        .targets
        .iter()
        .copied()
        .find(|(_, target)| *target == Target::Item(crate::screen::Panel::Commits, 2))
        .unwrap();
    let click = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: area.x + 2,
        row: area.y,
        modifiers: KeyModifiers::NONE,
    };
    let keybindings = TuiKeybindings::default();
    assert!(matches!(
        screen.mouse(click, &keybindings, ""),
        OverviewCommand::None
    ));
    assert_eq!(screen.commits.selected_item(), Some(2));
    assert_eq!(shown_paths(&screen), ["docs/guide.md"]);
    assert!(
        matches!(
            screen.mouse(click, &keybindings, ""),
            OverviewCommand::OpenDiff(_)
        ),
        "{target:?}"
    );
}
