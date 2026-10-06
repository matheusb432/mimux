//! Pure translation from UI key intents to PTY input bytes.

use mimux_models::{
    TerminalActionDefinition, TerminalKeyCombination, TerminalKeyCombinationModifier,
    terminal_control_byte,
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

/// Non-printable terminal keys emitted by Mimux controls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalKey {
    Enter,
    Esc,
    Tab,
    Backspace,
    Interrupt,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
}

pub(in crate::views::terminal) const fn terminal_arrow_key(
    direction: CardinalDirection,
) -> TerminalKey {
    match direction {
        CardinalDirection::Up => TerminalKey::Up,
        CardinalDirection::Right => TerminalKey::Right,
        CardinalDirection::Down => TerminalKey::Down,
        CardinalDirection::Left => TerminalKey::Left,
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
    let input = match keypress.key().as_ref() {
        "enter" => TerminalInput::Key(TerminalKey::Enter),
        "escape" => TerminalInput::Key(TerminalKey::Esc),
        "tab" => TerminalInput::Key(TerminalKey::Tab),
        "backspace" => TerminalInput::Key(TerminalKey::Backspace),
        "arrow_up" => TerminalInput::Key(TerminalKey::Up),
        "arrow_down" => TerminalInput::Key(TerminalKey::Down),
        "arrow_left" => TerminalInput::Key(TerminalKey::Left),
        "arrow_right" => TerminalInput::Key(TerminalKey::Right),
        "home" => TerminalInput::Key(TerminalKey::Home),
        "end" => TerminalInput::Key(TerminalKey::End),
        printable => single_printable_character(printable).map_or_else(
            || TerminalInput::Verbatim(printable.as_bytes().to_vec()),
            TerminalInput::Character,
        ),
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
    match (modifier, key) {
        (TerminalModifier::Ctrl, TerminalKey::Backspace) => return Some(vec![0x08]),
        (TerminalModifier::Alt, TerminalKey::Backspace) => return Some(vec![0x1b, 0x7f]),
        _ => {}
    }

    let final_byte = match key {
        TerminalKey::Up => b'A',
        TerminalKey::Down => b'B',
        TerminalKey::Right => b'C',
        TerminalKey::Left => b'D',
        TerminalKey::Home => b'H',
        TerminalKey::End => b'F',
        TerminalKey::Enter
        | TerminalKey::Esc
        | TerminalKey::Tab
        | TerminalKey::Backspace
        | TerminalKey::Interrupt => return None,
    };
    let modifier_parameter = match modifier {
        TerminalModifier::Ctrl => b'5',
        TerminalModifier::Alt => b'3',
    };

    Some(vec![0x1b, b'[', b'1', b';', modifier_parameter, final_byte])
}

fn terminal_key_bytes(key: TerminalKey) -> Vec<u8> {
    match key {
        TerminalKey::Enter => vec![b'\r'],
        TerminalKey::Esc => vec![0x1b],
        TerminalKey::Tab => vec![0x09],
        TerminalKey::Backspace => vec![0x7f],
        TerminalKey::Interrupt => vec![0x03],
        TerminalKey::Up => vec![0x1b, b'[', b'A'],
        TerminalKey::Down => vec![0x1b, b'[', b'B'],
        TerminalKey::Right => vec![0x1b, b'[', b'C'],
        TerminalKey::Left => vec![0x1b, b'[', b'D'],
        TerminalKey::Home => vec![0x1b, b'[', b'H'],
        TerminalKey::End => vec![0x1b, b'[', b'F'],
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
            (TerminalKey::Enter, b"\r".as_slice()),
            (TerminalKey::Esc, b"\x1b".as_slice()),
            (TerminalKey::Tab, b"\x09".as_slice()),
            (TerminalKey::Backspace, b"\x7f".as_slice()),
            (TerminalKey::Interrupt, b"\x03".as_slice()),
            (TerminalKey::Up, b"\x1b[A".as_slice()),
            (TerminalKey::Down, b"\x1b[B".as_slice()),
            (TerminalKey::Right, b"\x1b[C".as_slice()),
            (TerminalKey::Left, b"\x1b[D".as_slice()),
            (TerminalKey::Home, b"\x1b[H".as_slice()),
            (TerminalKey::End, b"\x1b[F".as_slice()),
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
            (CardinalDirection::Up, TerminalKey::Up),
            (CardinalDirection::Right, TerminalKey::Right),
            (CardinalDirection::Down, TerminalKey::Down),
            (CardinalDirection::Left, TerminalKey::Left),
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
                TerminalKey::Backspace,
                b"\x08".as_slice(),
                b"\x1b\x7f".as_slice(),
            ),
            (
                TerminalKey::Up,
                b"\x1b[1;5A".as_slice(),
                b"\x1b[1;3A".as_slice(),
            ),
            (
                TerminalKey::Down,
                b"\x1b[1;5B".as_slice(),
                b"\x1b[1;3B".as_slice(),
            ),
            (
                TerminalKey::Right,
                b"\x1b[1;5C".as_slice(),
                b"\x1b[1;3C".as_slice(),
            ),
            (
                TerminalKey::Left,
                b"\x1b[1;5D".as_slice(),
                b"\x1b[1;3D".as_slice(),
            ),
            (
                TerminalKey::Home,
                b"\x1b[1;5H".as_slice(),
                b"\x1b[1;3H".as_slice(),
            ),
            (
                TerminalKey::End,
                b"\x1b[1;5F".as_slice(),
                b"\x1b[1;3F".as_slice(),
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
    fn unsupported_modified_keys_do_not_disarm() {
        for (key, expected) in [
            (TerminalKey::Enter, b"\r".as_slice()),
            (TerminalKey::Esc, b"\x1b".as_slice()),
            (TerminalKey::Tab, b"\x09".as_slice()),
            (TerminalKey::Interrupt, b"\x03".as_slice()),
        ] {
            assert_unsupported_modified_key(key, expected);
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
                    TerminalKeyCombinationKey::try_new(key.to_owned()).unwrap(),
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
        ] {
            let definition = TerminalActionDefinition::KeyCombination(
                TerminalKeyCombination::try_new(
                    TerminalKeyCombinationKey::try_new(key.to_owned()).unwrap(),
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
