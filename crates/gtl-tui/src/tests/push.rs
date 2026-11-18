use gtl_models::{
    diffs::CommitId,
    failure::{ExternalDiagnostic, Failure, PushFailure},
    repository::PathCount,
    tui_keybindings::{TuiChords, TuiKeybindingAction, TuiKeybindings},
    viewer::ViewerPushId,
};
use gtl_wire::{
    terminal_diff::{TerminalChanges, TerminalCheckout, TerminalCommits, TerminalDiff},
    viewer::{
        ViewerCommitSummary, ViewerTheme,
        push::{CreateViewerPush, ViewerPushPreview, ViewerPushRequest},
    },
};
use ratatui::{
    buffer::Buffer,
    crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind},
    layout::Rect,
};

use super::{document, files, pager, screen, screen_buffer};
use crate::{
    dialog::{Confirmation, ConfirmationDetail, DialogChoice},
    document::Document,
    help,
    input::{self, Action},
    pager::{ComparisonSource, Mode, Pager},
    push::{self, PushId, PushReview},
    screen::Target,
    theme::ThemeStyles,
};

const REMOTE: &str = "origin (git@example.invalid:team/a-repository-name-long-enough-to-wrap.git)";

fn checkout() -> TerminalCheckout {
    TerminalCheckout {
        repository: std::path::PathBuf::from("//fixture.invalid/repositories/example-project")
            .try_into()
            .unwrap(),
        branch: "feature".to_owned().try_into().unwrap(),
    }
}

fn commit_id(seed: char) -> CommitId {
    seed.to_string().repeat(40).parse().unwrap()
}

fn commits(selected: Option<char>) -> TerminalCommits {
    TerminalCommits::try_new(
        ['c', 'b']
            .map(|seed| ViewerCommitSummary {
                id: commit_id(seed),
                subject: format!("Commit {seed}"),
                body: String::new(),
                committed_at: "2026-10-06T12:00:00-03:00".try_into().unwrap(),
                is_merge: false,
            })
            .to_vec(),
        selected.map_or(TerminalChanges::Comparison, |seed| {
            TerminalChanges::Commit(commit_id(seed))
        }),
    )
    .unwrap()
}

fn pushable_with(commits: TerminalCommits) -> Pager {
    let mut pager = pager();
    pager.replace(Document::from(
        TerminalDiff::try_new(
            "example-project · feature".into(),
            Vec::new(),
            Some(checkout()),
            commits,
            files(),
        )
        .unwrap(),
    ));
    pager
}

fn pushable() -> Pager {
    pushable_with(commits(None))
}

pub(crate) fn review(no_confirmation: bool) -> PushReview {
    let checkout = checkout();
    let detail = |label: &str, value: &str| ConfirmationDetail {
        label: label.into(),
        value: value.into(),
    };
    PushReview {
        id: PushId::new(0),
        request: ViewerPushRequest {
            id: ViewerPushId::generate(),
        },
        preview: ViewerPushPreview {
            repository: checkout.repository,
            project: None,
            branch: checkout.branch,
            remote_branch: "main".to_owned().try_into().unwrap(),
            remote: "origin".to_owned().try_into().unwrap(),
            remote_url: "git@example.invalid:team/example-project.git"
                .to_owned()
                .try_into()
                .unwrap(),
            commit: commit_id('c'),
            count: 2,
            uncommitted_paths: PathCount::new(1),
            no_confirmation,
            command: "git push".into(),
            command_arguments: Vec::new(),
        },
        confirmation: Confirmation {
            heading: "Confirm push".into(),
            details: vec![
                detail("Project", "example-project"),
                detail("Branch", "feature"),
                detail("Commits to push", "2"),
                detail("Remote", REMOTE),
                detail("Uncommitted files", "1 (not pushed)"),
            ],
            question: "Push these commits?".into(),
        },
    }
}

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn click(pager: &mut Pager, area: Rect) -> Action {
    input::mouse(
        pager,
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: area.x,
            row: area.y,
            modifiers: KeyModifiers::NONE,
        },
    )
}

fn action_area(pager: &Pager, choice: DialogChoice) -> Rect {
    pager
        .targets()
        .iter()
        .find(|(_, target)| *target == Target::Dialog(choice))
        .map(|&(area, _)| area)
        .unwrap()
}

fn text_at(buffer: &Buffer, area: Rect) -> String {
    (area.x..area.right())
        .map(|column| buffer[(column, area.y)].symbol())
        .collect()
}

fn describe(error: &anyhow::Error) -> String {
    format!("described: {error}")
}

#[test]
fn push_key_targets_the_selected_commit_or_else_the_newest() {
    let mut pager = pushable();
    assert!(matches!(
        input::handle(&mut pager, key(KeyCode::Char('p'))),
        Action::Push
    ));
    for (selected, expected) in [(None, 'c'), (Some('b'), 'b')] {
        let mut pager = pushable_with(commits(selected));
        assert_eq!(
            pager.begin_push(),
            Some(CreateViewerPush::Terminal {
                checkout: checkout(),
                commit: commit_id(expected),
            })
        );
        assert_eq!(pager.status, "Checking push…");
    }
    let mut uncommitted = pushable_with(TerminalCommits::default());
    assert_eq!(uncommitted.begin_push(), None);
    assert_eq!(
        uncommitted.status,
        "This comparison shows no commits to push"
    );
}

#[test]
fn uncommitted_changes_cannot_push_like_the_viewer() {
    let uncommitted = || {
        TerminalCommits::try_new(commits(None).list().to_vec(), TerminalChanges::Uncommitted)
            .unwrap()
    };
    let mut pager = pushable_with(uncommitted());
    assert_eq!(pager.begin_push(), None);
    assert_eq!(
        pager.status,
        "Uncommitted changes cannot push; push a commit from the overview"
    );
}

#[test]
fn text_comparisons_and_snapshots_without_a_branch_cannot_push() {
    let mut text = Pager::new(
        ThemeStyles::new(ViewerTheme::Dark, true),
        ComparisonSource::Text,
        TuiKeybindings::default(),
    );
    text.replace(document(files()));
    assert_eq!(text.begin_push(), None);
    assert_eq!(text.status, "Text and remote diffs cannot push");

    let mut detached = pager();
    detached.replace(document(files()));
    assert_eq!(detached.begin_push(), None);
    assert_eq!(
        detached.status,
        "No branch is checked out; press r to refresh"
    );
}

#[test]
fn review_opens_the_cli_confirmation_and_enter_confirms() {
    let mut pager = pushable();
    let review = review(false);
    let request = review.request;
    assert_eq!(pager.review_push(review), None);
    let view = screen(&mut pager, 120, 30);
    for text in [
        "Confirm push",
        "Project",
        "example-project",
        "Commits to push",
        "Uncommitted files",
        "1 (not pushed)",
        "Push these commits?",
        "Enter Push",
        "Esc Cancel",
    ] {
        assert!(view.contains(text), "{text} missing from the dialog");
    }

    assert!(matches!(
        input::handle(&mut pager, key(KeyCode::Char('j'))),
        Action::Continue
    ));
    assert!(matches!(pager.mode, Mode::Push(_)));
    let action = input::handle(&mut pager, key(KeyCode::Enter));
    assert!(matches!(
        action,
        Action::StartPush(start) if start.request == request && start.commits == 2
    ));
    assert!(matches!(pager.mode, Mode::Pager));
    assert_eq!(pager.status, "Pushing 2 commits…");
}

#[test]
fn escape_cancels_the_review_and_returns_to_the_diff() {
    for code in [KeyCode::Esc, KeyCode::Char('q'), KeyCode::Char('n')] {
        let mut pager = pushable();
        pager.review_push(review(false));
        assert!(matches!(
            input::handle(&mut pager, key(code)),
            Action::Continue
        ));
        assert!(matches!(pager.mode, Mode::Pager));
        assert_eq!(pager.status, "");
        assert!(screen(&mut pager, 120, 30).contains("src/first.rs"));
    }
}

#[test]
fn skipped_confirmation_starts_the_push_without_a_dialog() {
    let mut pager = pushable();
    let review = review(true);
    let request = review.request;
    let start = pager.review_push(review).unwrap();
    assert_eq!((start.request, start.commits), (request, 2));
    assert!(matches!(pager.mode, Mode::Pager));
    assert_eq!(pager.status, "Pushing 2 commits…");
}

#[test]
fn dialog_actions_stay_whole_and_clickable_on_narrow_terminals() {
    for (width, height, confirm, cancel) in [
        (45, 24, " Enter Push ", " Esc Cancel "),
        (45, 10, " Enter Push ", " Esc Cancel "),
        (24, 8, " Push ", " Cancel "),
    ] {
        let mut pager = pushable();
        pager.review_push(review(false));
        let buffer = screen_buffer(&mut pager, width, height);
        let confirm_area = action_area(&pager, DialogChoice::Confirm);
        let cancel_area = action_area(&pager, DialogChoice::Cancel);
        assert_eq!(text_at(&buffer, confirm_area), confirm, "{width}×{height}");
        assert_eq!(text_at(&buffer, cancel_area), cancel, "{width}×{height}");
        assert!(cancel_area.right() < width, "{width}×{height}");
        assert_eq!(pager.targets().len(), 2);

        assert!(matches!(click(&mut pager, cancel_area), Action::Continue));
        assert!(matches!(pager.mode, Mode::Pager));
        pager.review_push(review(false));
        screen_buffer(&mut pager, width, height);
        let confirm_area = action_area(&pager, DialogChoice::Confirm);
        assert!(matches!(
            click(&mut pager, confirm_area),
            Action::StartPush(_)
        ));
    }

    let mut pager = pushable();
    pager.review_push(review(false));
    let view = screen(&mut pager, 45, 24);
    assert!(view.contains("enough-to-wrap.git)"), "{view}");
}

#[test]
fn outcomes_read_like_the_cli_and_clear_on_refresh() {
    let failure_text = |failure| push::failure_text(failure, describe, "press r to refresh");
    assert_eq!(
        failure_text(Failure::Push(PushFailure::NothingToPush)),
        "Already up to date"
    );
    assert_eq!(
        failure_text(Failure::Push(PushFailure::CommitRemoved {
            commit: commit_id('c'),
        })),
        "The branch no longer contains cccccccccc; press r to refresh"
    );
    assert_eq!(
        failure_text(Failure::Push(PushFailure::GitFailed {
            diagnostic: ExternalDiagnostic::new("remote hung up"),
        })),
        "described: Git could not complete the push."
    );

    let mut pager = pushable();
    let start = pager.review_push(review(true)).unwrap();
    assert!(pager.push_progress.is_running());
    pager.push_finished(start.id, push::pushed_text(&start));
    assert!(!pager.push_progress.is_running());
    assert_eq!(pager.status, "Pushed 2 commits from example-project");
    pager.replace(document(files()));
    assert_eq!(pager.status, "");
}

#[test]
fn progress_counts_every_running_push_until_each_finishes() {
    let mut pager = pushable();
    let first = pager.review_push(review(true)).unwrap();
    let mut second = review(true);
    second.id = PushId::new(1);
    second.preview.count = 3;
    let second = pager.review_push(second).unwrap();
    let view = screen(&mut pager, 120, 30);
    assert!(view.contains("Pushing 5 commits in 2 pushes…"), "{view}");
    pager.push_finished(first.id, push::pushed_text(&first));
    let view = screen(&mut pager, 120, 30);
    assert!(view.contains("Pushing 3 commits…"), "{view}");
    pager.push_finished(second.id, push::pushed_text(&second));
    let view = screen(&mut pager, 120, 30);
    assert!(
        view.contains("Pushed 3 commits from example-project"),
        "{view}"
    );
    assert!(!view.contains("PUSHING"), "{view}");
}

#[test]
fn a_landed_push_marks_the_shown_commits_pushed() {
    let mut pager = pushable();
    assert_eq!(pager.pushed_label(), None);
    pager.push_landed(&commit_id('b'));
    assert_eq!(pager.pushed_label().as_deref(), Some(" ✓ 1 of 2 pushed"));
    assert!(screen(&mut pager, 120, 30).contains("✓ 1 of 2 pushed"));
    pager.push_landed(&commit_id('c'));
    assert_eq!(pager.pushed_label().as_deref(), Some(" ✓ pushed"));
    pager.push_landed(&commit_id('b'));
    assert_eq!(
        pager.pushed_label().as_deref(),
        Some(" ✓ pushed"),
        "an older landing keeps the newer mark"
    );

    let shown = |seed, tip| {
        pushable_with(commits(Some(seed)))
            .with_pushed(Some(commit_id(tip)))
            .pushed_label()
    };
    assert_eq!(shown('b', 'b').as_deref(), Some(" ✓ pushed"));
    assert_eq!(
        shown('c', 'b'),
        None,
        "the shown commit is newer than the push"
    );
}

#[test]
fn rebound_dialog_keys_and_refresh_hints_follow_the_configuration() {
    let keybindings = TuiKeybindings::try_from_overrides([
        (
            TuiKeybindingAction::ConfirmPush,
            TuiChords::parse_all(["ctrl+y"]).unwrap(),
        ),
        (
            TuiKeybindingAction::CancelPush,
            TuiChords::parse_all(["Esc", "x"]).unwrap(),
        ),
        (
            TuiKeybindingAction::Refresh,
            TuiChords::parse_all(["R"]).unwrap(),
        ),
    ])
    .unwrap();
    let mut pager = pushable();
    pager.restyle(ThemeStyles::new(ViewerTheme::Dark, true), keybindings);
    pager.replace(Document::from(
        TerminalDiff::try_new(
            "example-project · feature".into(),
            Vec::new(),
            Some(checkout()),
            commits(None),
            files(),
        )
        .unwrap(),
    ));
    pager.review_push(review(false));
    let view = screen(&mut pager, 120, 30);
    assert!(view.contains(" ctrl+y Push "), "{view}");
    assert!(view.contains(" Esc Cancel "), "{view}");
    for code in [KeyCode::Enter, KeyCode::Char('y'), KeyCode::Char('q')] {
        assert!(matches!(
            input::handle(&mut pager, key(code)),
            Action::Continue
        ));
        assert!(matches!(pager.mode, Mode::Push(_)));
    }
    assert!(matches!(
        input::handle(
            &mut pager,
            KeyEvent::new(KeyCode::Char('y'), KeyModifiers::CONTROL)
        ),
        Action::StartPush(_)
    ));
    pager.review_push(review(false));
    assert!(matches!(
        input::handle(&mut pager, key(KeyCode::Char('x'))),
        Action::Continue
    ));
    assert!(matches!(pager.mode, Mode::Pager));

    assert_eq!(
        push::failure_text(
            Failure::Push(PushFailure::CommitRemoved {
                commit: commit_id('c'),
            }),
            describe,
            &help::refresh_hint(pager.keybindings()),
        ),
        "The branch no longer contains cccccccccc; press R to refresh"
    );
    assert!(
        pager
            .help()
            .contains("When the branch no longer contains the commit to push, press R to refresh.")
    );
}
