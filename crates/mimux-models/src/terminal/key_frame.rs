//! Reads a key that a client input frame holds with its modifiers in an extended encoding:
//! xterm's modifyOtherKeys form, `CSI 27;modifiers;code~`, or the kitty keyboard protocol,
//! `CSI code[:alternates];modifiers[:event][;text]u`.

/// The kitty keyboard protocol's modifier bit for Alt, as modifyOtherKeys also numbers it.
pub(super) const MODIFIER_ALT: u16 = 0b10;
/// The modifier bit for Ctrl.
pub(super) const MODIFIER_CTRL: u16 = 0b100;
/// Caps Lock and Num Lock, which the kitty keyboard protocol reports beside the held modifiers.
const MODIFIER_LOCKS: u16 = 0b1100_0000;

/// How a client encoded a key with modifiers, which follows the keyboard mode the program asked
/// for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum KeyEncoding {
    /// A control byte, or `ESC` before the key for Alt.
    Legacy,
    ModifyOtherKeys,
    KittyKeyboard,
}

impl KeyEncoding {
    /// Ctrl and `letter`, a lowercase ASCII letter, as a client sends it in this encoding.
    pub(super) fn control_key(self, letter: u8) -> Vec<u8> {
        let held = MODIFIER_CTRL + 1;
        match self {
            Self::Legacy => vec![letter & 0x1f],
            Self::ModifyOtherKeys => format!("\x1b[27;{held};{letter}~").into_bytes(),
            Self::KittyKeyboard => format!("\x1b[{letter};{held}u").into_bytes(),
        }
    }
}

/// What a key event reports; only the kitty keyboard protocol reports repeats and releases.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum KeyEventKind {
    Press,
    Repeat,
    Release,
}

/// One key with its held modifiers, from a frame that holds nothing else.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct ExtendedKey {
    /// The key's Unicode code point.
    pub(super) code: u32,
    /// The held modifiers' bits, without the lock modifiers.
    pub(super) modifiers: u16,
    pub(super) event: KeyEventKind,
    pub(super) encoding: KeyEncoding,
}

impl ExtendedKey {
    pub(super) fn from_frame(frame: &[u8]) -> Option<Self> {
        let sequence = frame.strip_prefix(b"\x1b[")?;
        if let Some(parameters) = sequence.strip_suffix(b"~") {
            return modify_other_keys(parameters);
        }
        kitty_key_event(sequence.strip_suffix(b"u")?)
    }
}

/// Reads `27;modifiers;code`.
fn modify_other_keys(parameters: &[u8]) -> Option<ExtendedKey> {
    let mut fields = parameters.split(|byte| *byte == b';');
    if fields.next()? != b"27" {
        return None;
    }
    let modifiers = held_modifiers(fields.next()?)?;
    let code = parse_number(fields.next()?)?;
    fields.next().is_none().then_some(ExtendedKey {
        code,
        modifiers,
        event: KeyEventKind::Press,
        encoding: KeyEncoding::ModifyOtherKeys,
    })
}

/// Reads `code[:alternates];modifiers[:event][;text]`.
fn kitty_key_event(parameters: &[u8]) -> Option<ExtendedKey> {
    let mut fields = parameters.split(|byte| *byte == b';');
    let mut key = fields.next()?.split(|byte| *byte == b':');
    let code = parse_number(key.next()?)?;
    if !key.all(is_number_or_empty) {
        return None;
    }
    let mut modifier_field = fields.next()?.split(|byte| *byte == b':');
    let modifiers = held_modifiers(modifier_field.next()?)?;
    let event = match modifier_field.next() {
        None | Some(b"1") => KeyEventKind::Press,
        Some(b"2") => KeyEventKind::Repeat,
        Some(b"3") => KeyEventKind::Release,
        Some(_) => return None,
    };
    if modifier_field.next().is_some() {
        return None;
    }
    if let Some(text) = fields.next()
        && !text.split(|byte| *byte == b':').all(is_number_or_empty)
    {
        return None;
    }
    fields.next().is_none().then_some(ExtendedKey {
        code,
        modifiers,
        event,
        encoding: KeyEncoding::KittyKeyboard,
    })
}

/// The modifier bits that a field one above them names, without the lock modifiers.
fn held_modifiers(field: &[u8]) -> Option<u16> {
    let held = parse_number(field)?.checked_sub(1)?;
    u16::try_from(held).ok().map(|held| held & !MODIFIER_LOCKS)
}

fn parse_number(digits: &[u8]) -> Option<u32> {
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(digits).ok()?.parse().ok()
}

fn is_number_or_empty(digits: &[u8]) -> bool {
    digits.iter().all(u8::is_ascii_digit)
}

#[cfg(test)]
mod tests {
    use super::{ExtendedKey, KeyEncoding, KeyEventKind, MODIFIER_ALT, MODIFIER_CTRL};

    #[test]
    fn extended_keys_carry_their_code_held_modifiers_event_and_encoding() {
        let key = |code, modifiers, event, encoding| {
            Some(ExtendedKey {
                code,
                modifiers,
                event,
                encoding,
            })
        };
        let (press, repeat, release) = (
            KeyEventKind::Press,
            KeyEventKind::Repeat,
            KeyEventKind::Release,
        );
        let (xterm, kitty) = (KeyEncoding::ModifyOtherKeys, KeyEncoding::KittyKeyboard);
        for (frame, expected) in [
            (
                b"\x1b[27;5;113~".as_slice(),
                key(113, MODIFIER_CTRL, press, xterm),
            ),
            (b"\x1b[27;3;119~", key(119, MODIFIER_ALT, press, xterm)),
            (b"\x1b[113;5u", key(113, MODIFIER_CTRL, press, kitty)),
            (b"\x1b[113;69:2u", key(113, MODIFIER_CTRL, repeat, kitty)),
            (
                b"\x1b[113:81;133:3u",
                key(113, MODIFIER_CTRL, release, kitty),
            ),
            (
                b"\x1b[119::119;3;119u",
                key(119, MODIFIER_ALT, press, kitty),
            ),
            (b"\x1b[113u", None),
            (b"\x1b[113;0u", None),
            (b"\x1b[113;5:4u", None),
            (b"\x1b[113;5;xu", None),
            (b"\x1b[27;5;113;1~", None),
            (b"\x1b[28;5;113~", None),
            (b"\x1b[113;5", None),
        ] {
            assert_eq!(
                ExtendedKey::from_frame(frame),
                expected,
                "{}",
                frame.escape_ascii()
            );
        }
    }

    #[test]
    fn a_control_key_is_written_in_the_encoding_it_came_in() {
        assert_eq!(KeyEncoding::Legacy.control_key(b'd'), b"\x04");
        assert_eq!(
            KeyEncoding::ModifyOtherKeys.control_key(b'd'),
            b"\x1b[27;5;100~"
        );
        assert_eq!(KeyEncoding::KittyKeyboard.control_key(b'c'), b"\x1b[99;5u");
    }
}
