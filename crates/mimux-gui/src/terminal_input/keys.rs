//! GDK key events as the engine's physical keys and modifiers, after Ghostty 1.4.0's
//! `src/apprt/gtk/key.zig` and `keyEvent` in `src/apprt/gtk/class/surface.zig`.

use gtk4::gdk;
use mimux_terminal_engine::{Key, KeyAction, Modifiers};

/// Ghostty's keyval table: the keys a layout's symbol identifies regardless of position.
const KEYVAL_KEYS: &[(gdk::Key, Key)] = &[
    (gdk::Key::a, Key::A),
    (gdk::Key::b, Key::B),
    (gdk::Key::c, Key::C),
    (gdk::Key::d, Key::D),
    (gdk::Key::e, Key::E),
    (gdk::Key::f, Key::F),
    (gdk::Key::g, Key::G),
    (gdk::Key::h, Key::H),
    (gdk::Key::i, Key::I),
    (gdk::Key::j, Key::J),
    (gdk::Key::k, Key::K),
    (gdk::Key::l, Key::L),
    (gdk::Key::m, Key::M),
    (gdk::Key::n, Key::N),
    (gdk::Key::o, Key::O),
    (gdk::Key::p, Key::P),
    (gdk::Key::q, Key::Q),
    (gdk::Key::r, Key::R),
    (gdk::Key::s, Key::S),
    (gdk::Key::t, Key::T),
    (gdk::Key::u, Key::U),
    (gdk::Key::v, Key::V),
    (gdk::Key::w, Key::W),
    (gdk::Key::x, Key::X),
    (gdk::Key::y, Key::Y),
    (gdk::Key::z, Key::Z),
    (gdk::Key::_0, Key::Digit0),
    (gdk::Key::_1, Key::Digit1),
    (gdk::Key::_2, Key::Digit2),
    (gdk::Key::_3, Key::Digit3),
    (gdk::Key::_4, Key::Digit4),
    (gdk::Key::_5, Key::Digit5),
    (gdk::Key::_6, Key::Digit6),
    (gdk::Key::_7, Key::Digit7),
    (gdk::Key::_8, Key::Digit8),
    (gdk::Key::_9, Key::Digit9),
    (gdk::Key::semicolon, Key::Semicolon),
    (gdk::Key::space, Key::Space),
    (gdk::Key::apostrophe, Key::Quote),
    (gdk::Key::comma, Key::Comma),
    (gdk::Key::grave, Key::Backquote),
    (gdk::Key::period, Key::Period),
    (gdk::Key::slash, Key::Slash),
    (gdk::Key::minus, Key::Minus),
    (gdk::Key::equal, Key::Equal),
    (gdk::Key::bracketleft, Key::BracketLeft),
    (gdk::Key::bracketright, Key::BracketRight),
    (gdk::Key::backslash, Key::Backslash),
    (gdk::Key::Up, Key::ArrowUp),
    (gdk::Key::Down, Key::ArrowDown),
    (gdk::Key::Right, Key::ArrowRight),
    (gdk::Key::Left, Key::ArrowLeft),
    (gdk::Key::Home, Key::Home),
    (gdk::Key::End, Key::End),
    (gdk::Key::Insert, Key::Insert),
    (gdk::Key::Delete, Key::Delete),
    (gdk::Key::Caps_Lock, Key::CapsLock),
    (gdk::Key::Scroll_Lock, Key::ScrollLock),
    (gdk::Key::Num_Lock, Key::NumLock),
    (gdk::Key::Page_Up, Key::PageUp),
    (gdk::Key::Page_Down, Key::PageDown),
    (gdk::Key::Escape, Key::Escape),
    (gdk::Key::Return, Key::Enter),
    (gdk::Key::Tab, Key::Tab),
    (gdk::Key::BackSpace, Key::Backspace),
    (gdk::Key::Print, Key::PrintScreen),
    (gdk::Key::Pause, Key::Pause),
    (gdk::Key::F1, Key::F1),
    (gdk::Key::F2, Key::F2),
    (gdk::Key::F3, Key::F3),
    (gdk::Key::F4, Key::F4),
    (gdk::Key::F5, Key::F5),
    (gdk::Key::F6, Key::F6),
    (gdk::Key::F7, Key::F7),
    (gdk::Key::F8, Key::F8),
    (gdk::Key::F9, Key::F9),
    (gdk::Key::F10, Key::F10),
    (gdk::Key::F11, Key::F11),
    (gdk::Key::F12, Key::F12),
    (gdk::Key::F13, Key::F13),
    (gdk::Key::F14, Key::F14),
    (gdk::Key::F15, Key::F15),
    (gdk::Key::F16, Key::F16),
    (gdk::Key::F17, Key::F17),
    (gdk::Key::F18, Key::F18),
    (gdk::Key::F19, Key::F19),
    (gdk::Key::F20, Key::F20),
    (gdk::Key::F21, Key::F21),
    (gdk::Key::F22, Key::F22),
    (gdk::Key::F23, Key::F23),
    (gdk::Key::F24, Key::F24),
    (gdk::Key::F25, Key::F25),
    (gdk::Key::KP_0, Key::Numpad0),
    (gdk::Key::KP_1, Key::Numpad1),
    (gdk::Key::KP_2, Key::Numpad2),
    (gdk::Key::KP_3, Key::Numpad3),
    (gdk::Key::KP_4, Key::Numpad4),
    (gdk::Key::KP_5, Key::Numpad5),
    (gdk::Key::KP_6, Key::Numpad6),
    (gdk::Key::KP_7, Key::Numpad7),
    (gdk::Key::KP_8, Key::Numpad8),
    (gdk::Key::KP_9, Key::Numpad9),
    (gdk::Key::KP_Decimal, Key::NumpadDecimal),
    (gdk::Key::KP_Divide, Key::NumpadDivide),
    (gdk::Key::KP_Multiply, Key::NumpadMultiply),
    (gdk::Key::KP_Subtract, Key::NumpadSubtract),
    (gdk::Key::KP_Add, Key::NumpadAdd),
    (gdk::Key::KP_Enter, Key::NumpadEnter),
    (gdk::Key::KP_Equal, Key::NumpadEqual),
    (gdk::Key::KP_Separator, Key::NumpadSeparator),
    (gdk::Key::KP_Left, Key::NumpadLeft),
    (gdk::Key::KP_Right, Key::NumpadRight),
    (gdk::Key::KP_Up, Key::NumpadUp),
    (gdk::Key::KP_Down, Key::NumpadDown),
    (gdk::Key::KP_Page_Up, Key::NumpadPageUp),
    (gdk::Key::KP_Page_Down, Key::NumpadPageDown),
    (gdk::Key::KP_Home, Key::NumpadHome),
    (gdk::Key::KP_End, Key::NumpadEnd),
    (gdk::Key::KP_Insert, Key::NumpadInsert),
    (gdk::Key::KP_Delete, Key::NumpadDelete),
    (gdk::Key::KP_Begin, Key::NumpadBegin),
    (gdk::Key::Copy, Key::Copy),
    (gdk::Key::Cut, Key::Cut),
    (gdk::Key::Paste, Key::Paste),
    (gdk::Key::Shift_L, Key::ShiftLeft),
    (gdk::Key::Control_L, Key::ControlLeft),
    (gdk::Key::Alt_L, Key::AltLeft),
    (gdk::Key::Super_L, Key::MetaLeft),
    (gdk::Key::Shift_R, Key::ShiftRight),
    (gdk::Key::Control_R, Key::ControlRight),
    (gdk::Key::Alt_R, Key::AltRight),
    (gdk::Key::Super_R, Key::MetaRight),
];

/// The key a keyval names on its own, such as `Escape` wherever XKB put it.
fn key_from_keyval(keyval: gdk::Key) -> Option<Key> {
    KEYVAL_KEYS
        .iter()
        .find(|(candidate, _)| *candidate == keyval)
        .map(|(_, key)| *key)
}

/// Keyvals XKB gives keys it turns into modifiers, which GDK does not always report as modifier
/// events, such as `Mode_switch`; Ghostty's `isModifierKeyval`.
const MODIFIER_KEYVALS: &[gdk::Key] = &[
    gdk::Key::Shift_L,
    gdk::Key::Shift_R,
    gdk::Key::Shift_Lock,
    gdk::Key::Control_L,
    gdk::Key::Control_R,
    gdk::Key::Caps_Lock,
    gdk::Key::Meta_L,
    gdk::Key::Meta_R,
    gdk::Key::Alt_L,
    gdk::Key::Alt_R,
    gdk::Key::Super_L,
    gdk::Key::Super_R,
    gdk::Key::Hyper_L,
    gdk::Key::Hyper_R,
    gdk::Key::Num_Lock,
    gdk::Key::Mode_switch,
    gdk::Key::ISO_Lock,
    gdk::Key::ISO_Level2_Latch,
    gdk::Key::ISO_Level3_Shift,
    gdk::Key::ISO_Level3_Latch,
    gdk::Key::ISO_Level3_Lock,
    gdk::Key::ISO_Level5_Shift,
    gdk::Key::ISO_Level5_Latch,
    gdk::Key::ISO_Level5_Lock,
    gdk::Key::ISO_Group_Latch,
    gdk::Key::ISO_Group_Lock,
];

/// The physical key of an event, as Ghostty 1.4.0's `remapKey` resolves it: the key the layout's
/// `keyval` names when either it or the key at `keycode`'s position may be remapped, so options
/// such as `caps:swapescape` apply while writing system keys keep their position under non-Latin
/// layouts; no key for a modifier the keyval does not name, such as the `ISO_Level3_Shift` that
/// layouts with an Alt Graph key put on the right Alt key, since the key XKB turned into it would
/// otherwise reach the program; else the key at `keycode`'s position. `is_modifier` is whether
/// GDK reports the event as a modifier's.
pub(super) fn physical_key(keyval: gdk::Key, keycode: u32, is_modifier: bool) -> Key {
    let positional = Key::from_xkb_keycode(keycode);
    match key_from_keyval(keyval) {
        Some(remapped) if !positional.is_writing_system() || !remapped.is_writing_system() => {
            remapped
        }
        _ if is_modifier || MODIFIER_KEYVALS.contains(&keyval) => Key::Unidentified,
        _ => positional,
    }
}

/// GDK's modifier state as the engine's modifiers; GDK's lock modifier counts as Caps Lock.
pub(super) fn modifiers(state: gdk::ModifierType) -> Modifiers {
    [
        (gdk::ModifierType::SHIFT_MASK, Modifiers::SHIFT),
        (gdk::ModifierType::CONTROL_MASK, Modifiers::CONTROL),
        (gdk::ModifierType::ALT_MASK, Modifiers::ALT),
        (gdk::ModifierType::SUPER_MASK, Modifiers::SUPER),
        (gdk::ModifierType::LOCK_MASK, Modifiers::CAPS_LOCK),
    ]
    .into_iter()
    .filter(|(mask, _)| state.contains(*mask))
    .fold(Modifiers::empty(), |modifiers, (_, modifier)| {
        modifiers | modifier
    })
}

/// A key event's modifiers. GDK reports the state before the event, so a modifier key's own
/// press or release updates its modifier here, as Ghostty's `eventMods` does.
pub(super) fn key_event_modifiers(
    state: gdk::ModifierType,
    num_lock: bool,
    key: Key,
    action: KeyAction,
) -> Modifiers {
    let mut modifiers = self::modifiers(state);
    modifiers.set(Modifiers::NUM_LOCK, num_lock);
    let own = match key {
        Key::ShiftLeft | Key::ShiftRight => Modifiers::SHIFT,
        Key::ControlLeft | Key::ControlRight => Modifiers::CONTROL,
        Key::AltLeft | Key::AltRight => Modifiers::ALT,
        Key::MetaLeft | Key::MetaRight => Modifiers::SUPER,
        _ => return modifiers,
    };
    modifiers.set(own, action != KeyAction::Release);
    modifiers
}

/// The text a keyval types when no input method committed any; control characters type nothing
/// here because the key encoder produces them itself.
pub(super) fn keyval_text(keyval: gdk::Key) -> Option<String> {
    keyval
        .to_unicode()
        .filter(|character| *character >= ' ')
        .map(String::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// XKB keycodes on a US layout.
    const KEYCODE_A: u32 = 38;
    const KEYCODE_CAPS_LOCK: u32 = 66;
    const KEYCODE_ESCAPE: u32 = 9;
    const KEYCODE_DELETE: u32 = 119;
    const KEYCODE_RIGHT_ALT: u32 = 108;

    #[test]
    fn writing_system_keys_keep_their_position_and_others_follow_the_layout() {
        let key = |keyval, keycode| physical_key(keyval, keycode, false);
        assert_eq!(key(gdk::Key::a, KEYCODE_A), Key::A);
        // Shifted, the keyval names no key, so the position decides.
        assert_eq!(key(gdk::Key::A, KEYCODE_A), Key::A);
        // A Cyrillic layout types another letter at A's position.
        assert_eq!(key(gdk::Key::Cyrillic_ef, KEYCODE_A), Key::A);
        // A Dvorak-like layout moves letters, which keep their position too.
        assert_eq!(key(gdk::Key::o, KEYCODE_A), Key::A);
        // caps:swapescape puts Escape on the Caps Lock key and the other way around.
        assert_eq!(key(gdk::Key::Escape, KEYCODE_CAPS_LOCK), Key::Escape);
        assert_eq!(key(gdk::Key::Caps_Lock, KEYCODE_ESCAPE), Key::CapsLock);
    }

    #[test]
    fn keys_xkb_turns_into_unnamed_modifiers_are_no_key() {
        // AltGr layouts put ISO_Level3_Shift on the right Alt key.
        assert_eq!(
            physical_key(gdk::Key::ISO_Level3_Shift, KEYCODE_RIGHT_ALT, true),
            Key::Unidentified
        );
        assert_eq!(
            physical_key(gdk::Key::Alt_R, KEYCODE_RIGHT_ALT, true),
            Key::AltRight
        );
        // GDK does not report Mode_switch as a modifier.
        assert_eq!(
            physical_key(gdk::Key::Mode_switch, KEYCODE_DELETE, false),
            Key::Unidentified
        );
        // A modifier event whose keyval names nothing Ghostty knows.
        assert_eq!(
            physical_key(gdk::Key::VoidSymbol, KEYCODE_DELETE, true),
            Key::Unidentified
        );
        assert_eq!(
            physical_key(gdk::Key::VoidSymbol, KEYCODE_DELETE, false),
            Key::Delete
        );
    }

    #[test]
    fn modifier_keys_update_their_own_modifier() {
        let shift = gdk::ModifierType::SHIFT_MASK;
        assert_eq!(
            key_event_modifiers(
                gdk::ModifierType::empty(),
                false,
                Key::ShiftLeft,
                KeyAction::Press
            ),
            Modifiers::SHIFT
        );
        assert_eq!(
            key_event_modifiers(shift, false, Key::ShiftRight, KeyAction::Release),
            Modifiers::empty()
        );
        assert_eq!(
            key_event_modifiers(
                gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::LOCK_MASK,
                true,
                Key::A,
                KeyAction::Press
            ),
            Modifiers::CONTROL | Modifiers::CAPS_LOCK | Modifiers::NUM_LOCK
        );
    }

    #[test]
    fn keyvals_type_printable_characters_only() {
        assert_eq!(keyval_text(gdk::Key::a).as_deref(), Some("a"));
        assert_eq!(keyval_text(gdk::Key::exclam).as_deref(), Some("!"));
        assert_eq!(keyval_text(gdk::Key::eacute).as_deref(), Some("é"));
        assert_eq!(keyval_text(gdk::Key::Return), None);
        assert_eq!(keyval_text(gdk::Key::Shift_L), None);
    }
}
