use gtl_models::tui_keybindings::{TuiChords, TuiKeybindingAction, TuiKeybindings};
use gtl_wire::viewer::ViewerTheme;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::{document, files, pager, press, screen};
use crate::{
    document::FileIndex,
    input::{self, Action},
    motion::Direction,
    pager::{ComparisonSource, Mode, Pager},
    theme::ThemeStyles,
};

const WIDE: (u16, u16) = (120, 30);
const NARROW: (u16, u16) = (45, 30);

fn send(pager: &mut Pager, code: KeyCode) -> Action {
    input::handle(pager, KeyEvent::new(code, KeyModifiers::NONE))
}

fn loaded(width: u16, height: u16) -> Pager {
    let mut pager = pager();
    pager.replace(document(files()));
    screen(&mut pager, width, height);
    pager
}

fn rebound(overrides: &[(TuiKeybindingAction, &[&str])]) -> Pager {
    let keybindings = TuiKeybindings::try_from_overrides(
        overrides
            .iter()
            .map(|(action, raw)| (*action, TuiChords::parse_all(raw.iter().copied()).unwrap())),
    )
    .unwrap();
    let mut pager = Pager::new(
        ThemeStyles::new(ViewerTheme::Dark, true),
        ComparisonSource::Repository,
        keybindings,
    );
    pager.replace(document(files()));
    pager
}

#[test]
fn horizontal_keys_pan_only_an_unwrapped_view() {
    for (width, height) in [WIDE, NARROW] {
        for (left, right) in [
            (KeyCode::Char('h'), KeyCode::Char('l')),
            (KeyCode::Left, KeyCode::Right),
        ] {
            let mut pager = loaded(width, height);
            send(&mut pager, KeyCode::Char('j'));
            send(&mut pager, KeyCode::Char('j'));
            let reading = pager.offset();
            send(&mut pager, right);
            assert_eq!(pager.pan_columns(), 0, "wrapped views do not pan");
            assert!(matches!(pager.mode, Mode::Pager));
            send(&mut pager, KeyCode::Char('w'));
            send(&mut pager, right);
            send(&mut pager, right);
            assert_eq!(pager.pan_columns(), 8);
            send(&mut pager, left);
            assert_eq!(pager.pan_columns(), 4);
            send(&mut pager, left);
            send(&mut pager, left);
            assert_eq!(pager.pan_columns(), 0);
            assert_eq!(pager.offset(), reading, "{width}×{height}");
        }
    }
}

#[test]
fn hunk_keys_are_parentheses_and_brackets_ask_for_another_project() {
    let mut pager = loaded(45, 12);
    let hunk = pager.layout().hunk_starts()[0];
    press(&mut pager, ')');
    assert_eq!(pager.offset(), pager.layout().screen_start(hunk));
    press(&mut pager, 'G');
    let end = pager.offset();
    assert!(end > pager.layout().screen_start(hunk));
    for (key, expected) in [('[', Direction::Backward), (']', Direction::Forward)] {
        assert!(matches!(
            send(&mut pager, KeyCode::Char(key)),
            Action::Project(direction) if direction == expected
        ));
        assert_eq!(pager.offset(), end, "{key} moved the diff");
    }
    press(&mut pager, '(');
    assert_eq!(pager.offset(), pager.layout().screen_start(hunk));
}

#[test]
fn rebound_keys_dispatch_and_replace_the_defaults_in_help_and_controls() {
    let mut pager = rebound(&[
        (TuiKeybindingAction::MoveDown, &["J", "Down"]),
        (TuiKeybindingAction::MoveLeft, &["alt+h"]),
        (TuiKeybindingAction::NextFile, &["e"]),
        (TuiKeybindingAction::Search, &["f"]),
        (TuiKeybindingAction::Help, &["F1"]),
        (TuiKeybindingAction::Quit, &["x"]),
        (TuiKeybindingAction::Push, &[]),
    ]);
    let toolbar = screen(&mut pager, WIDE.0, WIDE.1);
    for label in [" { e File ", " f Find ", " x Quit "] {
        assert!(toolbar.contains(label), "{label} missing from the toolbar");
    }

    send(&mut pager, KeyCode::Char('J'));
    assert_eq!(pager.offset(), 1);
    send(&mut pager, KeyCode::Char('j'));
    assert_eq!(pager.offset(), 1);
    send(&mut pager, KeyCode::Char('e'));
    assert_eq!(pager.current_file(), Some(FileIndex::new(1)));
    assert!(matches!(
        send(&mut pager, KeyCode::Char('q')),
        Action::Continue
    ));
    assert!(matches!(
        send(&mut pager, KeyCode::Char('p')),
        Action::Continue
    ));
    assert!(matches!(send(&mut pager, KeyCode::Char('x')), Action::Quit));

    send(&mut pager, KeyCode::Char('w'));
    send(&mut pager, KeyCode::Char('l'));
    send(&mut pager, KeyCode::Char('h'));
    assert_eq!(pager.pan_columns(), 4);
    input::handle(
        &mut pager,
        KeyEvent::new(KeyCode::Char('h'), KeyModifiers::ALT),
    );
    assert_eq!(pager.pan_columns(), 0);

    send(&mut pager, KeyCode::F(1));
    assert!(matches!(pager.mode, Mode::Help { .. }));
    for row in ["J, Down", "alt+h", "(unbound)", "Press F1 or x to return"] {
        assert!(pager.help().contains(row), "{row} missing from help");
    }
    send(&mut pager, KeyCode::Char('x'));
    assert!(matches!(pager.mode, Mode::Pager));
}

#[test]
fn the_find_field_types_characters_that_name_actions() {
    let mut pager = loaded(WIDE.0, WIDE.1);
    for key in "/qxjh?".chars() {
        press(&mut pager, key);
    }
    assert!(matches!(pager.mode, Mode::Search(_)));
    assert!(screen(&mut pager, WIDE.0, WIDE.1).contains(" / qxjh?▏"));
    send(&mut pager, KeyCode::Esc);
    assert!(matches!(pager.mode, Mode::Pager));
}
