//! Pure translation from UI key intents to PTY input bytes.

use mimux_models::{
    TerminalActionDefinition, TerminalKeyCombination, TerminalKeyCombinationKey,
    TerminalKeyCombinationModifier, TerminalNamedKey, terminal_control_byte,
};

use crate::shared::ui::cardinal_direction::CardinalDirection;

/// Delay before a held terminal key starts repetition.
pub(in crate::views::terminal) const TERMINAL_KEY_REPEAT_DELAY_MS: u32 = 150;
/// Interval between held terminal-key repetitions.
pub(in crate::views::terminal) const TERMINAL_KEY_REPEAT_INTERVAL_MS: u32 = 50;

/// One terminal input before VT byte encoding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TerminalInput {
    Character(char),
    Key(TerminalKey),
    Verbatim(Vec<u8>),
}

impl TerminalInput {
    /// Classifies xterm data without treating encoded control sequences as characters.
    #[must_use]
    pub fn from_xterm_data(data: String) -> Self {
        single_printable_character(&data)
            .map_or_else(|| Self::Verbatim(data.into_bytes()), Self::Character)
    }
}

/// Non-printable terminal keys emitted by controls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalKey {
    Named(TerminalNamedKey),
    Interrupt,
}

pub(in crate::views::terminal) const fn terminal_arrow_key(
    direction: CardinalDirection,
) -> TerminalKey {
    TerminalKey::Named(match direction {
        CardinalDirection::Up => TerminalNamedKey::ArrowUp,
        CardinalDirection::Right => TerminalNamedKey::ArrowRight,
        CardinalDirection::Down => TerminalNamedKey::ArrowDown,
        CardinalDirection::Left => TerminalNamedKey::ArrowLeft,
    })
}

/// The VT sequence family a named key is encoded with.
#[derive(Clone, Copy)]
enum NamedKeySequence {
    Byte(u8),
    Csi(u8),
    Ss3(u8),
    Tilde(&'static [u8]),
}

const fn named_key_sequence(key: TerminalNamedKey) -> NamedKeySequence {
    match key {
        TerminalNamedKey::Enter => NamedKeySequence::Byte(b'\r'),
        TerminalNamedKey::Escape => NamedKeySequence::Byte(0x1b),
        TerminalNamedKey::Tab => NamedKeySequence::Byte(0x09),
        TerminalNamedKey::Backspace => NamedKeySequence::Byte(0x7f),
        TerminalNamedKey::ArrowUp => NamedKeySequence::Csi(b'A'),
        TerminalNamedKey::ArrowDown => NamedKeySequence::Csi(b'B'),
        TerminalNamedKey::ArrowRight => NamedKeySequence::Csi(b'C'),
        TerminalNamedKey::ArrowLeft => NamedKeySequence::Csi(b'D'),
        TerminalNamedKey::Home => NamedKeySequence::Csi(b'H'),
        TerminalNamedKey::End => NamedKeySequence::Csi(b'F'),
        TerminalNamedKey::Insert => NamedKeySequence::Tilde(b"2"),
        TerminalNamedKey::Delete => NamedKeySequence::Tilde(b"3"),
        TerminalNamedKey::PageUp => NamedKeySequence::Tilde(b"5"),
        TerminalNamedKey::PageDown => NamedKeySequence::Tilde(b"6"),
        TerminalNamedKey::F1 => NamedKeySequence::Ss3(b'P'),
        TerminalNamedKey::F2 => NamedKeySequence::Ss3(b'Q'),
        TerminalNamedKey::F3 => NamedKeySequence::Ss3(b'R'),
        TerminalNamedKey::F4 => NamedKeySequence::Ss3(b'S'),
        TerminalNamedKey::F5 => NamedKeySequence::Tilde(b"15"),
        TerminalNamedKey::F6 => NamedKeySequence::Tilde(b"17"),
        TerminalNamedKey::F7 => NamedKeySequence::Tilde(b"18"),
        TerminalNamedKey::F8 => NamedKeySequence::Tilde(b"19"),
        TerminalNamedKey::F9 => NamedKeySequence::Tilde(b"20"),
        TerminalNamedKey::F10 => NamedKeySequence::Tilde(b"21"),
        TerminalNamedKey::F11 => NamedKeySequence::Tilde(b"23"),
        TerminalNamedKey::F12 => NamedKeySequence::Tilde(b"24"),
    }
}

/// A sticky modifier armed on the keybar, applied to one supported following input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalModifier {
    Ctrl,
    Alt,
}

/// Encoded PTY bytes and the sticky modifier state after encoding.
#[derive(Debug, PartialEq, Eq)]
pub struct TerminalInputEncoding {
    bytes: Vec<u8>,
    armed_modifier: Option<TerminalModifier>,
}

impl TerminalInputEncoding {
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    #[must_use]
    pub const fn armed_modifier(&self) -> Option<TerminalModifier> {
        self.armed_modifier
    }

    #[must_use]
    pub fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }
}

/// Encodes one terminal input and consumes the armed modifier only when it was applied.
#[must_use]
pub fn encode_terminal_input(
    input: TerminalInput,
    armed_modifier: Option<TerminalModifier>,
) -> TerminalInputEncoding {
    let (bytes, modifier_applied) = match (armed_modifier, input) {
        (None, input) => (unmodified_input_bytes(input), false),
        (Some(modifier), TerminalInput::Character(character)) => {
            modified_character_bytes(modifier, character).map_or_else(
                || (character_bytes(character), false),
                |bytes| (bytes, true),
            )
        }
        (Some(modifier), TerminalInput::Key(key)) => modified_key_bytes(modifier, key)
            .map_or_else(|| (terminal_key_bytes(key), false), |bytes| (bytes, true)),
        (Some(_), TerminalInput::Verbatim(bytes)) => (bytes, false),
    };

    TerminalInputEncoding {
        bytes,
        armed_modifier: if modifier_applied {
            None
        } else {
            armed_modifier
        },
    }
}

/// Returns the PTY bytes represented by one validated terminal action.
#[must_use]
pub fn terminal_action_bytes(definition: &TerminalActionDefinition) -> Option<Vec<u8>> {
    match definition {
        TerminalActionDefinition::Text(action) => {
            let mut bytes = action.text().as_ref().as_bytes().to_vec();
            if action.submit() {
                bytes.push(b'\r');
            }
            Some(bytes)
        }
        TerminalActionDefinition::KeyCombination(keypress) => {
            Some(terminal_key_combination_bytes(keypress))
        }
        TerminalActionDefinition::BuiltIn(_) => None,
    }
}

fn terminal_key_combination_bytes(keypress: &TerminalKeyCombination) -> Vec<u8> {
    let input = match keypress.key() {
        TerminalKeyCombinationKey::Named(key) => TerminalInput::Key(TerminalKey::Named(key)),
        TerminalKeyCombinationKey::Printable(key) => TerminalInput::Character(key.character()),
    };
    let modifier = keypress.modifier().map(|modifier| match modifier {
        TerminalKeyCombinationModifier::Control => TerminalModifier::Ctrl,
        TerminalKeyCombinationModifier::Alt => TerminalModifier::Alt,
    });

    encode_terminal_input(input, modifier).into_bytes()
}

fn single_printable_character(data: &str) -> Option<char> {
    let mut characters = data.chars();
    let character = characters.next()?;
    (characters.next().is_none() && !character.is_control()).then_some(character)
}

fn unmodified_input_bytes(input: TerminalInput) -> Vec<u8> {
    match input {
        TerminalInput::Character(character) => character_bytes(character),
        TerminalInput::Key(key) => terminal_key_bytes(key),
        TerminalInput::Verbatim(bytes) => bytes,
    }
}

fn character_bytes(character: char) -> Vec<u8> {
    let mut buffer = [0; 4];
    character.encode_utf8(&mut buffer).as_bytes().to_vec()
}

fn modified_character_bytes(modifier: TerminalModifier, character: char) -> Option<Vec<u8>> {
    match modifier {
        TerminalModifier::Ctrl => terminal_control_byte(character).map(|byte| vec![byte]),
        TerminalModifier::Alt => {
            let mut bytes = Vec::with_capacity(character.len_utf8() + 1);
            bytes.push(0x1b);
            bytes.extend_from_slice(&character_bytes(character));
            Some(bytes)
        }
    }
}

fn modified_key_bytes(modifier: TerminalModifier, key: TerminalKey) -> Option<Vec<u8>> {
    match key {
        TerminalKey::Named(key) => modified_named_key_bytes(modifier, key),
        TerminalKey::Interrupt => None,
    }
}

fn modified_named_key_bytes(modifier: TerminalModifier, key: TerminalNamedKey) -> Option<Vec<u8>> {
    let modifier_parameter = match modifier {
        TerminalModifier::Ctrl => b'5',
        TerminalModifier::Alt => b'3',
    };
    match (named_key_sequence(key), modifier) {
        (NamedKeySequence::Byte(_), TerminalModifier::Ctrl) => {
            (key == TerminalNamedKey::Backspace).then(|| vec![0x08])
        }
        (NamedKeySequence::Byte(byte), TerminalModifier::Alt) => Some(vec![0x1b, byte]),
        (NamedKeySequence::Csi(final_byte) | NamedKeySequence::Ss3(final_byte), _) => {
            Some(vec![0x1b, b'[', b'1', b';', modifier_parameter, final_byte])
        }
        (NamedKeySequence::Tilde(number), _) => {
            let mut bytes = vec![0x1b, b'['];
            bytes.extend_from_slice(number);
            bytes.extend_from_slice(&[b';', modifier_parameter, b'~']);
            Some(bytes)
        }
    }
}

fn terminal_key_bytes(key: TerminalKey) -> Vec<u8> {
    match key {
        TerminalKey::Named(key) => named_key_bytes(key),
        TerminalKey::Interrupt => vec![0x03],
    }
}

fn named_key_bytes(key: TerminalNamedKey) -> Vec<u8> {
    match named_key_sequence(key) {
        NamedKeySequence::Byte(byte) => vec![byte],
        NamedKeySequence::Csi(final_byte) => vec![0x1b, b'[', final_byte],
        NamedKeySequence::Ss3(final_byte) => vec![0x1b, b'O', final_byte],
        NamedKeySequence::Tilde(number) => {
            let mut bytes = vec![0x1b, b'['];
            bytes.extend_from_slice(number);
            bytes.push(b'~');
            bytes
        }
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        TerminalActionText, TerminalKeyCombinationKey, TerminalKeyCombinationModifier,
        TerminalTextAction,
    };

    use super::*;

    fn assert_unsupported_modified_key(key: TerminalKey, expected: &[u8]) {
        for modifier in [TerminalModifier::Ctrl, TerminalModifier::Alt] {
            assert_encoding(
                TerminalInput::Key(key),
                Some(modifier),
                expected,
                Some(modifier),
            );
        }
    }

    fn assert_encoding(
        input: TerminalInput,
        modifier: Option<TerminalModifier>,
        expected_bytes: &[u8],
        expected_modifier: Option<TerminalModifier>,
    ) {
        let encoding = encode_terminal_input(input, modifier);
        assert_eq!(encoding.bytes(), expected_bytes);
        assert_eq!(encoding.armed_modifier(), expected_modifier);
    }

    #[test]
    fn unmodified_keys_are_vt100() {
        for (key, expected) in [
            (
                TerminalKey::Named(TerminalNamedKey::Enter),
                b"\r".as_slice(),
            ),
            (
                TerminalKey::Named(TerminalNamedKey::Escape),
                b"\x1b".as_slice(),
            ),
            (
                TerminalKey::Named(TerminalNamedKey::Tab),
                b"\x09".as_slice(),
            ),
            (
                TerminalKey::Named(TerminalNamedKey::Backspace),
                b"\x7f".as_slice(),
            ),
            (TerminalKey::Interrupt, b"\x03".as_slice()),
            (
                TerminalKey::Named(TerminalNamedKey::ArrowUp),
                b"\x1b[A".as_slice(),
            ),
            (
                TerminalKey::Named(TerminalNamedKey::ArrowDown),
                b"\x1b[B".as_slice(),
            ),
            (
                TerminalKey::Named(TerminalNamedKey::ArrowRight),
                b"\x1b[C".as_slice(),
            ),
            (
                TerminalKey::Named(TerminalNamedKey::ArrowLeft),
                b"\x1b[D".as_slice(),
            ),
            (
                TerminalKey::Named(TerminalNamedKey::Home),
                b"\x1b[H".as_slice(),
            ),
            (
                TerminalKey::Named(TerminalNamedKey::End),
                b"\x1b[F".as_slice(),
            ),
            (
                TerminalKey::Named(TerminalNamedKey::Insert),
                b"\x1b[2~".as_slice(),
            ),
            (
                TerminalKey::Named(TerminalNamedKey::Delete),
                b"\x1b[3~".as_slice(),
            ),
            (
                TerminalKey::Named(TerminalNamedKey::PageUp),
                b"\x1b[5~".as_slice(),
            ),
            (
                TerminalKey::Named(TerminalNamedKey::PageDown),
                b"\x1b[6~".as_slice(),
            ),
            (
                TerminalKey::Named(TerminalNamedKey::F1),
                b"\x1bOP".as_slice(),
            ),
            (
                TerminalKey::Named(TerminalNamedKey::F4),
                b"\x1bOS".as_slice(),
            ),
            (
                TerminalKey::Named(TerminalNamedKey::F5),
                b"\x1b[15~".as_slice(),
            ),
            (
                TerminalKey::Named(TerminalNamedKey::F12),
                b"\x1b[24~".as_slice(),
            ),
        ] {
            assert_encoding(TerminalInput::Key(key), None, expected, None);
        }
    }

    #[test]
    fn terminal_key_repeat_uses_the_phone_keybar_timing() {
        assert_eq!(TERMINAL_KEY_REPEAT_DELAY_MS, 150);
        assert_eq!(TERMINAL_KEY_REPEAT_INTERVAL_MS, 50);
    }

    #[test]
    fn cardinal_directions_select_terminal_arrow_keys() {
        for (direction, expected) in [
            (
                CardinalDirection::Up,
                TerminalKey::Named(TerminalNamedKey::ArrowUp),
            ),
            (
                CardinalDirection::Right,
                TerminalKey::Named(TerminalNamedKey::ArrowRight),
            ),
            (
                CardinalDirection::Down,
                TerminalKey::Named(TerminalNamedKey::ArrowDown),
            ),
            (
                CardinalDirection::Left,
                TerminalKey::Named(TerminalNamedKey::ArrowLeft),
            ),
        ] {
            assert_eq!(terminal_arrow_key(direction), expected);
        }
    }

    #[test]
    fn ctrl_characters_map_to_terminal_control_bytes() {
        for byte in b'A'..=b'Z' {
            assert_encoding(
                TerminalInput::Character(char::from(byte)),
                Some(TerminalModifier::Ctrl),
                &[byte - b'A' + 1],
                None,
            );
        }
        for byte in b'a'..=b'z' {
            assert_encoding(
                TerminalInput::Character(char::from(byte)),
                Some(TerminalModifier::Ctrl),
                &[byte - b'a' + 1],
                None,
            );
        }
        for (character, expected) in [
            (' ', 0x00),
            ('@', 0x00),
            ('2', 0x00),
            ('[', 0x1b),
            ('3', 0x1b),
            ('\\', 0x1c),
            ('4', 0x1c),
            (']', 0x1d),
            ('5', 0x1d),
            ('^', 0x1e),
            ('6', 0x1e),
            ('_', 0x1f),
            ('/', 0x1f),
            ('7', 0x1f),
            ('?', 0x7f),
            ('8', 0x7f),
        ] {
            assert_encoding(
                TerminalInput::Character(character),
                Some(TerminalModifier::Ctrl),
                &[expected],
                None,
            );
        }
    }

    #[test]
    fn unsupported_ctrl_character_is_sent_verbatim_and_remains_armed() {
        assert_encoding(
            TerminalInput::Character('1'),
            Some(TerminalModifier::Ctrl),
            b"1",
            Some(TerminalModifier::Ctrl),
        );
        assert_encoding(
            TerminalInput::Character('\u{00e7}'),
            Some(TerminalModifier::Ctrl),
            b"\xc3\xa7",
            Some(TerminalModifier::Ctrl),
        );
    }

    #[test]
    fn alt_prefixes_a_character_with_escape_and_disarms() {
        assert_encoding(
            TerminalInput::Character('\u{00e7}'),
            Some(TerminalModifier::Alt),
            b"\x1b\xc3\xa7",
            None,
        );
    }

    #[test]
    fn modified_special_keys_match_xterm_protocol() {
        for (key, ctrl_bytes, alt_bytes) in [
            (
                TerminalKey::Named(TerminalNamedKey::Backspace),
                b"\x08".as_slice(),
                b"\x1b\x7f".as_slice(),
            ),
            (
                TerminalKey::Named(TerminalNamedKey::ArrowUp),
                b"\x1b[1;5A".as_slice(),
                b"\x1b[1;3A".as_slice(),
            ),
            (
                TerminalKey::Named(TerminalNamedKey::ArrowDown),
                b"\x1b[1;5B".as_slice(),
                b"\x1b[1;3B".as_slice(),
            ),
            (
                TerminalKey::Named(TerminalNamedKey::ArrowRight),
                b"\x1b[1;5C".as_slice(),
                b"\x1b[1;3C".as_slice(),
            ),
            (
                TerminalKey::Named(TerminalNamedKey::ArrowLeft),
                b"\x1b[1;5D".as_slice(),
                b"\x1b[1;3D".as_slice(),
            ),
            (
                TerminalKey::Named(TerminalNamedKey::Home),
                b"\x1b[1;5H".as_slice(),
                b"\x1b[1;3H".as_slice(),
            ),
            (
                TerminalKey::Named(TerminalNamedKey::End),
                b"\x1b[1;5F".as_slice(),
                b"\x1b[1;3F".as_slice(),
            ),
            (
                TerminalKey::Named(TerminalNamedKey::Delete),
                b"\x1b[3;5~".as_slice(),
                b"\x1b[3;3~".as_slice(),
            ),
            (
                TerminalKey::Named(TerminalNamedKey::PageDown),
                b"\x1b[6;5~".as_slice(),
                b"\x1b[6;3~".as_slice(),
            ),
            (
                TerminalKey::Named(TerminalNamedKey::F1),
                b"\x1b[1;5P".as_slice(),
                b"\x1b[1;3P".as_slice(),
            ),
            (
                TerminalKey::Named(TerminalNamedKey::F10),
                b"\x1b[21;5~".as_slice(),
                b"\x1b[21;3~".as_slice(),
            ),
        ] {
            assert_encoding(
                TerminalInput::Key(key),
                Some(TerminalModifier::Ctrl),
                ctrl_bytes,
                None,
            );
            assert_encoding(
                TerminalInput::Key(key),
                Some(TerminalModifier::Alt),
                alt_bytes,
                None,
            );
        }
    }

    #[test]
    fn alt_prefixes_byte_keys_with_escape() {
        for (key, expected) in [
            (TerminalNamedKey::Enter, b"\x1b\r".as_slice()),
            (TerminalNamedKey::Escape, b"\x1b\x1b".as_slice()),
            (TerminalNamedKey::Tab, b"\x1b\x09".as_slice()),
        ] {
            assert_encoding(
                TerminalInput::Key(TerminalKey::Named(key)),
                Some(TerminalModifier::Alt),
                expected,
                None,
            );
        }
    }

    #[test]
    fn unsupported_modified_keys_do_not_disarm() {
        for (key, expected) in [
            (TerminalNamedKey::Enter, b"\r".as_slice()),
            (TerminalNamedKey::Escape, b"\x1b".as_slice()),
            (TerminalNamedKey::Tab, b"\x09".as_slice()),
        ] {
            assert_encoding(
                TerminalInput::Key(TerminalKey::Named(key)),
                Some(TerminalModifier::Ctrl),
                expected,
                Some(TerminalModifier::Ctrl),
            );
        }
        assert_unsupported_modified_key(TerminalKey::Interrupt, b"\x03");
    }

    #[test]
    fn named_keys_encode_exactly_the_modifiers_key_combinations_accept() {
        for key in TerminalNamedKey::ALL {
            for (modifier, terminal_modifier) in [
                (
                    TerminalKeyCombinationModifier::Control,
                    TerminalModifier::Ctrl,
                ),
                (TerminalKeyCombinationModifier::Alt, TerminalModifier::Alt),
            ] {
                let encoding = encode_terminal_input(
                    TerminalInput::Key(TerminalKey::Named(key)),
                    Some(terminal_modifier),
                );

                assert_eq!(
                    encoding.armed_modifier().is_none(),
                    key.supports_modifier(modifier),
                    "{modifier} + {key}"
                );
            }
        }
    }

    #[test]
    fn verbatim_input_does_not_consume_an_armed_modifier() {
        assert_encoding(
            TerminalInput::Verbatim(b"paste".to_vec()),
            Some(TerminalModifier::Alt),
            b"paste",
            Some(TerminalModifier::Alt),
        );
        assert_encoding(
            TerminalInput::Verbatim(b"\x1b[A".to_vec()),
            Some(TerminalModifier::Ctrl),
            b"\x1b[A",
            Some(TerminalModifier::Ctrl),
        );
    }

    #[test]
    fn xterm_data_distinguishes_characters_from_encoded_or_batched_input() {
        assert_eq!(
            TerminalInput::from_xterm_data("x".to_string()),
            TerminalInput::Character('x')
        );
        assert_eq!(
            TerminalInput::from_xterm_data("\u{00e7}".to_string()),
            TerminalInput::Character('\u{00e7}')
        );
        assert_eq!(
            TerminalInput::from_xterm_data("\x1b[A".to_string()),
            TerminalInput::Verbatim(b"\x1b[A".to_vec())
        );
        assert_eq!(
            TerminalInput::from_xterm_data("paste".to_string()),
            TerminalInput::Verbatim(b"paste".to_vec())
        );
        assert_eq!(
            TerminalInput::from_xterm_data("\x7f".to_string()),
            TerminalInput::Verbatim(b"\x7f".to_vec())
        );
    }

    #[test]
    fn command_palette_text_optionally_submits_with_enter() {
        for (submit, expected) in [
            (false, b"git status".as_slice()),
            (true, b"git status\r".as_slice()),
        ] {
            let definition = TerminalActionDefinition::Text(TerminalTextAction::new(
                TerminalActionText::try_new("git status".to_owned()).unwrap(),
                submit,
            ));

            assert_eq!(
                terminal_action_bytes(&definition).as_deref(),
                Some(expected)
            );
        }
    }

    #[test]
    fn command_palette_special_keys_use_terminal_sequences() {
        for (key, expected) in [
            ("enter", b"\r".as_slice()),
            ("escape", b"\x1b".as_slice()),
            ("arrow_up", b"\x1b[A".as_slice()),
            ("end", b"\x1b[F".as_slice()),
        ] {
            let definition = TerminalActionDefinition::KeyCombination(
                TerminalKeyCombination::try_new(
                    key.parse::<TerminalKeyCombinationKey>().unwrap(),
                    None,
                )
                .unwrap(),
            );
            assert_eq!(
                terminal_action_bytes(&definition).as_deref(),
                Some(expected)
            );
        }
    }

    #[test]
    fn command_palette_modifiers_share_the_terminal_encoder() {
        for (key, modifier, expected) in [
            (
                "c",
                TerminalKeyCombinationModifier::Control,
                b"\x03".as_slice(),
            ),
            (
                "/",
                TerminalKeyCombinationModifier::Control,
                b"\x1f".as_slice(),
            ),
            (
                "c",
                TerminalKeyCombinationModifier::Alt,
                b"\x1bc".as_slice(),
            ),
            (
                "end",
                TerminalKeyCombinationModifier::Control,
                b"\x1b[1;5F".as_slice(),
            ),
            (
                "enter",
                TerminalKeyCombinationModifier::Alt,
                b"\x1b\r".as_slice(),
            ),
        ] {
            let definition = TerminalActionDefinition::KeyCombination(
                TerminalKeyCombination::try_new(
                    key.parse::<TerminalKeyCombinationKey>().unwrap(),
                    Some(modifier),
                )
                .unwrap(),
            );
            assert_eq!(
                terminal_action_bytes(&definition).as_deref(),
                Some(expected)
            );
        }
    }
}
