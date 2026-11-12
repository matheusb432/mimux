//! Keys and modifiers that the window's own surfaces, such as its panels, the palette, the task
//! picker, and the quake's list, read alike: a key and its keypad or ISO twin mean the same, Ctrl,
//! Alt, and Super make a key a chord, and Ctrl+Delete or Ctrl+K kills.

use gtk4::gdk;

/// Ctrl, Alt, and Super, which make a key a chord for the window's keybindings or the terminal;
/// Shift alone leaves a key to the surface, since it picks a character or reverses a step.
const CHORD_MODIFIERS: gdk::ModifierType = gdk::ModifierType::CONTROL_MASK
    .union(gdk::ModifierType::ALT_MASK)
    .union(gdk::ModifierType::SUPER_MASK);

/// The modifiers that change what a surface's key means: the chord modifiers and Shift.
const MEANING_MODIFIERS: gdk::ModifierType = CHORD_MODIFIERS.union(gdk::ModifierType::SHIFT_MASK);

/// `key` with its keypad or ISO twin read as the main keyboard's key, so a surface matches one
/// name for both: the keypad's Enter, arrows, Home, End, Page Up, Page Down, Delete, and Tab, and
/// the ISO Enter. Shift+Tab stays `ISO_Left_Tab`, which steps back.
#[must_use]
pub fn main_key(key: gdk::Key) -> gdk::Key {
    match key {
        gdk::Key::KP_Enter | gdk::Key::ISO_Enter => gdk::Key::Return,
        gdk::Key::KP_Up => gdk::Key::Up,
        gdk::Key::KP_Down => gdk::Key::Down,
        gdk::Key::KP_Left => gdk::Key::Left,
        gdk::Key::KP_Right => gdk::Key::Right,
        gdk::Key::KP_Home => gdk::Key::Home,
        gdk::Key::KP_End => gdk::Key::End,
        gdk::Key::KP_Page_Up => gdk::Key::Page_Up,
        gdk::Key::KP_Page_Down => gdk::Key::Page_Down,
        gdk::Key::KP_Delete => gdk::Key::Delete,
        gdk::Key::KP_Tab => gdk::Key::Tab,
        key => key,
    }
}

/// Whether `key` is Enter, from the main keyboard, the keypad, or an ISO layout.
#[must_use]
pub fn is_enter(key: gdk::Key) -> bool {
    main_key(key) == gdk::Key::Return
}

/// Whether `modifiers` hold Ctrl, Alt, or Super.
#[must_use]
pub fn holds_chord_modifier(modifiers: gdk::ModifierType) -> bool {
    modifiers.intersects(CHORD_MODIFIERS)
}

/// Whether `modifiers` hold none of Ctrl, Shift, Alt, and Super.
#[must_use]
pub fn is_plain(modifiers: gdk::ModifierType) -> bool {
    !modifiers.intersects(MEANING_MODIFIERS)
}

/// Whether `key` with `modifiers` kills the selected session: Ctrl+Delete or Ctrl+K.
#[must_use]
pub fn is_kill(key: gdk::Key, modifiers: gdk::ModifierType) -> bool {
    modifiers.contains(gdk::ModifierType::CONTROL_MASK)
        && matches!(main_key(key), gdk::Key::Delete | gdk::Key::k | gdk::Key::K)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keypad_and_iso_twins_read_as_the_main_keyboards_keys() {
        for (key, main) in [
            (gdk::Key::KP_Enter, gdk::Key::Return),
            (gdk::Key::ISO_Enter, gdk::Key::Return),
            (gdk::Key::KP_Down, gdk::Key::Down),
            (gdk::Key::KP_Page_Up, gdk::Key::Page_Up),
            (gdk::Key::KP_Tab, gdk::Key::Tab),
            (gdk::Key::ISO_Left_Tab, gdk::Key::ISO_Left_Tab),
            (gdk::Key::KP_1, gdk::Key::KP_1),
        ] {
            assert_eq!(main_key(key), main, "{key:?}");
        }
        assert!(is_enter(gdk::Key::KP_Enter));
        assert!(!is_enter(gdk::Key::space));
    }

    #[test]
    fn shift_keeps_a_key_unchorded_and_lock_keys_keep_it_plain() {
        let shift = gdk::ModifierType::SHIFT_MASK;
        let locks = gdk::ModifierType::LOCK_MASK | gdk::ModifierType::BUTTON1_MASK;
        assert!(!holds_chord_modifier(shift | locks));
        assert!(holds_chord_modifier(gdk::ModifierType::SUPER_MASK | shift));
        assert!(is_plain(locks));
        assert!(!is_plain(shift));
    }

    #[test]
    fn ctrl_with_delete_or_k_kills() {
        let control = gdk::ModifierType::CONTROL_MASK;
        assert!(is_kill(gdk::Key::KP_Delete, control));
        assert!(is_kill(
            gdk::Key::K,
            control | gdk::ModifierType::SHIFT_MASK
        ));
        assert!(!is_kill(gdk::Key::k, gdk::ModifierType::empty()));
        assert!(!is_kill(gdk::Key::BackSpace, control));
    }
}
