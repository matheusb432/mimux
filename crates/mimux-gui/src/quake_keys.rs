//! The quake session list's own keys while it takes the keyboard, which Ghostty has no keybinding
//! actions for, so they stay fixed. Window keybindings, such as `goto_tab` and
//! `toggle_command_palette`, reach the window before the list sees a key.

use gtk4::gdk;
use mimux_gui::{
    key_classes::{is_kill, main_key},
    quake::list::QuakeListCommand,
};

/// The command `key` with `modifiers` runs in the list, if any.
pub(crate) fn list_command(
    key: gdk::Key,
    modifiers: gdk::ModifierType,
) -> Option<QuakeListCommand> {
    if modifiers.contains(gdk::ModifierType::SUPER_MASK) {
        return None;
    }
    // Other control chords belong to the terminal and the window's keybindings.
    if modifiers.contains(gdk::ModifierType::CONTROL_MASK) {
        return is_kill(key, modifiers).then_some(QuakeListCommand::Kill);
    }
    if let Some(digit) = key
        .to_unicode()
        .and_then(|character| character.to_digit(10))
        && let Some(index) = usize::try_from(digit)
            .ok()
            .and_then(|digit| digit.checked_sub(1))
    {
        return Some(QuakeListCommand::Jump(index));
    }
    Some(match main_key(key) {
        gdk::Key::Escape => QuakeListCommand::Close,
        gdk::Key::Return | gdk::Key::space => QuakeListCommand::Activate,
        gdk::Key::Up | gdk::Key::k => QuakeListCommand::Up,
        gdk::Key::Down | gdk::Key::j => QuakeListCommand::Down,
        gdk::Key::Left => QuakeListCommand::CycleHost { forward: false },
        gdk::Key::Right => QuakeListCommand::CycleHost { forward: true },
        gdk::Key::Delete => QuakeListCommand::CloseSession,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digits_jump_named_keys_move_and_control_chords_pass_through() {
        let plain = gdk::ModifierType::empty();
        let alt = gdk::ModifierType::ALT_MASK;
        let control = gdk::ModifierType::CONTROL_MASK;
        for (key, modifiers, expected) in [
            (gdk::Key::_1, plain, Some(QuakeListCommand::Jump(0))),
            (gdk::Key::_3, alt, Some(QuakeListCommand::Jump(2))),
            (gdk::Key::KP_9, plain, Some(QuakeListCommand::Jump(8))),
            (gdk::Key::_0, plain, None),
            (gdk::Key::Return, plain, Some(QuakeListCommand::Activate)),
            (gdk::Key::Escape, plain, Some(QuakeListCommand::Close)),
            (gdk::Key::Down, plain, Some(QuakeListCommand::Down)),
            (
                gdk::Key::Left,
                plain,
                Some(QuakeListCommand::CycleHost { forward: false }),
            ),
            (
                gdk::Key::KP_Right,
                plain,
                Some(QuakeListCommand::CycleHost { forward: true }),
            ),
            (
                gdk::Key::Delete,
                plain,
                Some(QuakeListCommand::CloseSession),
            ),
            (gdk::Key::Delete, control, Some(QuakeListCommand::Kill)),
            (gdk::Key::k, control, Some(QuakeListCommand::Kill)),
            (gdk::Key::Page_Down, control, None),
            (gdk::Key::T, control, None),
            (gdk::Key::x, plain, None),
        ] {
            assert_eq!(
                list_command(key, modifiers),
                expected,
                "{key:?} {modifiers:?}"
            );
        }
    }
}
