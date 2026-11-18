//! The needs-you sheet's own keys while it takes the keyboard, and the jump chord the quake
//! answers in its window, which Ghostty has no keybinding actions for, so they stay fixed. Window
//! keybindings reach the window before the sheet sees a key, and the jump chord before them.

use gtk4::gdk;
use mimux_gui::{key_classes::main_key, window_shell::agents::inbox::InboxCommand};

/// What a key does while the sheet holds the keyboard.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum SheetKey {
    Command(InboxCommand),
    /// A key without Ctrl, Alt, or Super that the sheet has no command for, which the sheet keeps
    /// so that neither the terminal nor a focus move such as Tab's takes the keyboard from it.
    Held,
    /// A chord with Ctrl, Alt, or Super, which goes on to the toolkit.
    PassedOn,
}

/// What `key` with `modifiers` does in the sheet.
pub(crate) fn sheet_key(key: gdk::Key, modifiers: gdk::ModifierType) -> SheetKey {
    let chorded = gdk::ModifierType::CONTROL_MASK
        | gdk::ModifierType::ALT_MASK
        | gdk::ModifierType::SUPER_MASK;
    if modifiers.intersects(chorded) {
        return SheetKey::PassedOn;
    }
    inbox_command(key).map_or(SheetKey::Held, SheetKey::Command)
}

/// The command `key` runs in the sheet without Ctrl, Alt, or Super, if any.
fn inbox_command(key: gdk::Key) -> Option<InboxCommand> {
    if let Some(digit) = key
        .to_unicode()
        .and_then(|character| character.to_digit(10))
        && let Some(index) = digit
            .checked_sub(1)
            .and_then(|index| u8::try_from(index).ok())
    {
        return Some(InboxCommand::Choose(index));
    }
    Some(match main_key(key) {
        gdk::Key::Escape => InboxCommand::Close,
        gdk::Key::Return => InboxCommand::Activate {
            activation_token: None,
        },
        gdk::Key::Up | gdk::Key::k => InboxCommand::Up,
        gdk::Key::Down | gdk::Key::j => InboxCommand::Down,
        gdk::Key::a | gdk::Key::A => InboxCommand::Allow,
        gdk::Key::d | gdk::Key::D => InboxCommand::Deny,
        gdk::Key::r | gdk::Key::R => InboxCommand::Retry,
        gdk::Key::s | gdk::Key::S => InboxCommand::OpenShell,
        _ => return None,
    })
}

/// Whether `key` with `modifiers` is Ctrl+Shift+Space, which jumps to the agent that waited
/// longest, as Mimux Shell's waiting-agent shortcut does from anywhere on GNOME.
pub(crate) fn is_jump_chord(key: gdk::Key, modifiers: gdk::ModifierType) -> bool {
    let chord = gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SHIFT_MASK;
    let others = gdk::ModifierType::ALT_MASK | gdk::ModifierType::SUPER_MASK;
    matches!(key, gdk::Key::space | gdk::Key::KP_Space)
        && modifiers.contains(chord)
        && !modifiers.intersects(others)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_answer_digits_choose_other_keys_stay_and_chords_pass_through() {
        let plain = gdk::ModifierType::empty();
        let shift = gdk::ModifierType::SHIFT_MASK;
        let control = gdk::ModifierType::CONTROL_MASK;
        let activate = SheetKey::Command(InboxCommand::Activate {
            activation_token: None,
        });
        for (key, modifiers, expected) in [
            (gdk::Key::a, plain, SheetKey::Command(InboxCommand::Allow)),
            (gdk::Key::A, shift, SheetKey::Command(InboxCommand::Allow)),
            (gdk::Key::d, plain, SheetKey::Command(InboxCommand::Deny)),
            (gdk::Key::r, plain, SheetKey::Command(InboxCommand::Retry)),
            (
                gdk::Key::s,
                plain,
                SheetKey::Command(InboxCommand::OpenShell),
            ),
            (
                gdk::Key::S,
                shift,
                SheetKey::Command(InboxCommand::OpenShell),
            ),
            (
                gdk::Key::_1,
                plain,
                SheetKey::Command(InboxCommand::Choose(0)),
            ),
            (
                gdk::Key::KP_3,
                plain,
                SheetKey::Command(InboxCommand::Choose(2)),
            ),
            (gdk::Key::_0, plain, SheetKey::Held),
            (gdk::Key::Return, plain, activate.clone()),
            (gdk::Key::KP_Enter, plain, activate),
            (
                gdk::Key::Escape,
                plain,
                SheetKey::Command(InboxCommand::Close),
            ),
            (gdk::Key::j, plain, SheetKey::Command(InboxCommand::Down)),
            (gdk::Key::Up, plain, SheetKey::Command(InboxCommand::Up)),
            (gdk::Key::x, plain, SheetKey::Held),
            (gdk::Key::Tab, plain, SheetKey::Held),
            (gdk::Key::ISO_Left_Tab, shift, SheetKey::Held),
            (gdk::Key::Left, plain, SheetKey::Held),
            (gdk::Key::Right, plain, SheetKey::Held),
            (gdk::Key::a, control, SheetKey::PassedOn),
            (gdk::Key::Tab, control, SheetKey::PassedOn),
        ] {
            assert_eq!(sheet_key(key, modifiers), expected, "{key:?} {modifiers:?}");
        }
    }

    #[test]
    fn only_control_shift_space_jumps() {
        let chord = gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SHIFT_MASK;
        assert!(is_jump_chord(gdk::Key::space, chord));
        assert!(!is_jump_chord(
            gdk::Key::space,
            gdk::ModifierType::CONTROL_MASK
        ));
        assert!(!is_jump_chord(
            gdk::Key::space,
            chord | gdk::ModifierType::SUPER_MASK
        ));
        assert!(!is_jump_chord(gdk::Key::Return, chord));
    }
}
