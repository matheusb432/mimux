//! The quake session list's own keys while it takes the keyboard, which Ghostty has no keybinding
//! actions for, so they stay fixed. Window keybindings, such as `goto_tab` and
//! `toggle_command_palette`, reach the window before the list sees a key.

use gtk4::gdk;
use mimux_gui::quake::list::QuakeListCommand;

/// The command `key` with `modifiers` runs in the list, if any.
pub(crate) fn list_command(
    key: gdk::Key,
    modifiers: gdk::ModifierType,
) -> Option<QuakeListCommand> {
    let control = modifiers.contains(gdk::ModifierType::CONTROL_MASK);
    if modifiers.contains(gdk::ModifierType::SUPER_MASK) {
        return None;
    }
    // Control chords belong to the terminal and the window's keybindings.
    if control {
        return None;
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
    Some(match key {
        gdk::Key::Escape => QuakeListCommand::Close,
        gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::ISO_Enter | gdk::Key::space => {
            QuakeListCommand::Activate
        }
        gdk::Key::Up | gdk::Key::KP_Up | gdk::Key::k => QuakeListCommand::Up,
        gdk::Key::Down | gdk::Key::KP_Down | gdk::Key::j => QuakeListCommand::Down,
        gdk::Key::Delete | gdk::Key::KP_Delete => QuakeListCommand::CloseSession,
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
                gdk::Key::Delete,
                plain,
                Some(QuakeListCommand::CloseSession),
            ),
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
