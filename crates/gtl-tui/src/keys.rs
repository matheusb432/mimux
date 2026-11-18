use gtl_models::tui_keybindings::{TuiChord, TuiKey, TuiModifier};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

const MODIFIERS: [(KeyModifiers, TuiModifier); 3] = [
    (KeyModifiers::CONTROL, TuiModifier::Control),
    (KeyModifiers::ALT, TuiModifier::Alt),
    (KeyModifiers::SHIFT, TuiModifier::Shift),
];

pub(super) fn is_fixed_quit(key: KeyEvent) -> bool {
    key.modifiers.contains(KeyModifiers::CONTROL) && matches!(key.code, KeyCode::Char('c' | 'C'))
}

pub(super) fn typed_character(key: KeyEvent) -> Option<char> {
    match key.code {
        KeyCode::Char(character)
            if !key
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
        {
            Some(character)
        }
        _ => None,
    }
}

/// Shifted characters such as `G` and `{` already carry their shift.
pub(super) fn chord(key: KeyEvent) -> Option<TuiChord> {
    let tui_key = match key.code {
        KeyCode::Char(character) => TuiKey::Character(character),
        KeyCode::F(number) => TuiKey::Function(number),
        KeyCode::Enter => TuiKey::Enter,
        KeyCode::Esc => TuiKey::Escape,
        KeyCode::Tab => TuiKey::Tab,
        KeyCode::BackTab => TuiKey::BackTab,
        KeyCode::Backspace => TuiKey::Backspace,
        KeyCode::Delete => TuiKey::Delete,
        KeyCode::Insert => TuiKey::Insert,
        KeyCode::Up => TuiKey::Up,
        KeyCode::Down => TuiKey::Down,
        KeyCode::Left => TuiKey::Left,
        KeyCode::Right => TuiKey::Right,
        KeyCode::Home => TuiKey::Home,
        KeyCode::End => TuiKey::End,
        KeyCode::PageUp => TuiKey::PageUp,
        KeyCode::PageDown => TuiKey::PageDown,
        _ => return None,
    };
    if !(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SHIFT).contains(key.modifiers) {
        return None;
    }
    let modifiers = MODIFIERS
        .into_iter()
        .filter(|(flag, modifier)| {
            key.modifiers.contains(*flag)
                && !(*modifier == TuiModifier::Shift && matches!(tui_key, TuiKey::Character(_)))
        })
        .map(|(_, modifier)| modifier)
        .collect();
    TuiChord::new(tui_key, modifiers).ok()
}

#[cfg(test)]
mod tests {
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    use super::{chord, is_fixed_quit, typed_character};

    fn event(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
        KeyEvent::new(code, modifiers)
    }

    #[test]
    fn events_normalize_to_the_chords_bindings_name() {
        for (code, modifiers, expected) in [
            (KeyCode::Char('G'), KeyModifiers::SHIFT, "G"),
            (KeyCode::Char('{'), KeyModifiers::SHIFT, "{"),
            (KeyCode::Char('?'), KeyModifiers::NONE, "?"),
            (KeyCode::Char(' '), KeyModifiers::NONE, "Space"),
            (KeyCode::Char('D'), KeyModifiers::CONTROL, "ctrl+d"),
            (KeyCode::Char('x'), KeyModifiers::ALT, "alt+x"),
            (KeyCode::BackTab, KeyModifiers::SHIFT, "shift+Tab"),
            (KeyCode::Down, KeyModifiers::SHIFT, "shift+Down"),
            (KeyCode::F(5), KeyModifiers::NONE, "F5"),
        ] {
            assert_eq!(
                chord(event(code, modifiers)).map(|chord| chord.to_string()),
                Some(expected.to_owned()),
                "{code:?} {modifiers:?}"
            );
        }
        for (code, modifiers) in [
            (KeyCode::Char('j'), KeyModifiers::SUPER),
            (KeyCode::CapsLock, KeyModifiers::NONE),
            (KeyCode::Char('c'), KeyModifiers::CONTROL),
        ] {
            assert_eq!(chord(event(code, modifiers)), None, "{code:?}");
        }
    }

    #[test]
    fn ctrl_c_quits_and_only_plain_characters_type() {
        assert!(is_fixed_quit(event(
            KeyCode::Char('C'),
            KeyModifiers::CONTROL | KeyModifiers::SHIFT
        )));
        assert!(!is_fixed_quit(event(
            KeyCode::Char('c'),
            KeyModifiers::NONE
        )));
        assert_eq!(
            typed_character(event(KeyCode::Char('Q'), KeyModifiers::SHIFT)),
            Some('Q')
        );
        assert_eq!(
            typed_character(event(KeyCode::Char('q'), KeyModifiers::ALT)),
            None
        );
        assert_eq!(
            typed_character(event(KeyCode::Down, KeyModifiers::NONE)),
            None
        );
    }
}
