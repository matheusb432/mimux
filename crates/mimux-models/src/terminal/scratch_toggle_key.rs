//! Recognizes Alt+w, the key that toggles an attachment's scratch companion, in client input.

use super::key_frame::{ExtendedKey, KeyEventKind, MODIFIER_ALT};

/// The code point of `w`.
const KEY_CODE_W: u32 = 119;

/// What one input frame means to an attachment that toggles its scratch companion with Alt+w.
///
/// Clients send each key in a frame of its own, encoded as the program asked: `ESC w`, xterm's
/// modifyOtherKeys form, or the kitty keyboard protocol, which also reports releases and repeats
/// to programs that ask for them. A frame holding anything besides the key is other input, as
/// is Alt+Shift+w.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScratchToggleInput {
    /// Alt+w pressed, or repeating while held.
    Toggle,
    /// Alt+w released; it belongs to the toggle, so no program receives it.
    Release,
    /// Input for the program the attachment shows.
    Other,
}

impl ScratchToggleInput {
    #[must_use]
    pub fn from_frame(frame: &[u8]) -> Self {
        if frame == b"\x1bw" {
            return Self::Toggle;
        }
        match ExtendedKey::from_frame(frame) {
            Some(key) if key.code == KEY_CODE_W && key.modifiers == MODIFIER_ALT => {
                match key.event {
                    KeyEventKind::Press | KeyEventKind::Repeat => Self::Toggle,
                    KeyEventKind::Release => Self::Release,
                }
            }
            _ => Self::Other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ScratchToggleInput;

    fn classify(frame: &[u8]) -> ScratchToggleInput {
        ScratchToggleInput::from_frame(frame)
    }

    #[test]
    fn alt_w_toggles_in_every_encoding_a_client_sends() {
        for frame in [
            b"\x1bw".as_slice(),
            b"\x1b[27;3;119~",
            b"\x1b[119;3u",
            b"\x1b[119;3:1u",
            b"\x1b[119;3:2u",
            b"\x1b[119:87;3u",
            b"\x1b[119::119;3u",
            b"\x1b[119;67u",
            b"\x1b[119;195:1u",
            b"\x1b[119;3;119u",
        ] {
            assert_eq!(
                classify(frame),
                ScratchToggleInput::Toggle,
                "{}",
                frame.escape_ascii()
            );
        }
    }

    #[test]
    fn a_kitty_release_of_alt_w_belongs_to_the_toggle() {
        assert_eq!(classify(b"\x1b[119;3:3u"), ScratchToggleInput::Release);
        assert_eq!(classify(b"\x1b[119;67:3u"), ScratchToggleInput::Release);
    }

    #[test]
    fn other_keys_and_frames_with_more_than_alt_w_reach_the_program() {
        for frame in [
            b"w".as_slice(),
            b"\x1b",
            b"\x1bW",
            b"\x1bww",
            b"a\x1bw",
            b"\x1b[27;4;119~",
            b"\x1b[27;3;87~",
            b"\x1b[119u",
            b"\x1b[119;4u",
            b"\x1b[119;7u",
            b"\x1b[119;1u",
            b"\x1b[119;0u",
            b"\x1b[119;u",
            b"\x1b[87;3u",
            b"\x1b[1190;3u",
            b"\x1b[119;3:4u",
            b"\x1b[119;3:1:1u",
            b"\x1b[119;3;xu",
            b"\x1b[119;3;119;1u",
            b"\x1b[119;3",
            b"\x1b[200~\x1bw\x1b[201~",
        ] {
            assert_eq!(
                classify(frame),
                ScratchToggleInput::Other,
                "{}",
                frame.escape_ascii()
            );
        }
    }
}
