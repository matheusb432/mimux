//! Recognizes Ctrl+Q, the key that quits the coding agent a terminal runs, in client input, and
//! writes the keys that quit each agent.

use super::key_frame::{ExtendedKey, KeyEncoding, KeyEventKind, MODIFIER_CTRL};
use crate::agents::AgentHarness;

/// The code points of `q` and `Q`; extended encodings may report either.
const KEY_CODES_Q: [u32; 2] = [113, 81];
const LEGACY_CTRL_Q: u8 = 0x11;

/// What one input frame means to an attachment that quits agents with Ctrl+Q.
///
/// Clients send each key in a frame of its own, encoded as the program asked: a control byte,
/// xterm's modifyOtherKeys form, or the kitty keyboard protocol, which also reports releases and
/// repeats to programs that ask for them. A frame holding anything besides the key is other
/// input, as is Ctrl+Shift+Q.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum QuitKeyInput {
    /// Ctrl+Q pressed, or repeating while held.
    Press(QuitKeyPress),
    /// Ctrl+Q released.
    Release,
    /// Input for the program the attachment shows.
    Other,
}

impl QuitKeyInput {
    #[must_use]
    pub fn from_frame(frame: &[u8]) -> Self {
        if frame == [LEGACY_CTRL_Q] {
            return Self::Press(QuitKeyPress {
                encoding: KeyEncoding::Legacy,
            });
        }
        match ExtendedKey::from_frame(frame) {
            Some(key) if KEY_CODES_Q.contains(&key.code) && key.modifiers == MODIFIER_CTRL => {
                match key.event {
                    KeyEventKind::Press | KeyEventKind::Repeat => Self::Press(QuitKeyPress {
                        encoding: key.encoding,
                    }),
                    KeyEventKind::Release => Self::Release,
                }
            }
            _ => Self::Other,
        }
    }
}

/// A Ctrl+Q press, in the encoding the client sent it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct QuitKeyPress {
    encoding: KeyEncoding,
}

impl QuitKeyPress {
    /// The keystrokes that quit `agent`, each written as the client wrote Ctrl+Q: Ctrl+D for
    /// Codex, and Ctrl+C, Ctrl+D, Ctrl+D for Claude Code, whose Ctrl+C clears a typed prompt and
    /// whose Ctrl+D quits when pressed twice.
    #[must_use]
    pub fn agent_quit_keystrokes(self, agent: AgentHarness) -> Vec<Vec<u8>> {
        let letters: &[u8] = match agent {
            AgentHarness::Codex => b"d",
            AgentHarness::ClaudeCode => b"cdd",
        };
        letters
            .iter()
            .map(|letter| self.encoding.control_key(*letter))
            .collect()
    }
}

/// The coding agent among the processes in a terminal's foreground, named as the OS names them;
/// Codex wins over Claude Code, as in the tmux binding.
///
/// Codex's launcher can lead the group as `node` while `codex` runs beside it, so every member
/// counts, not only the group's leader.
#[must_use]
pub fn foreground_agent_from_process_names<'name>(
    process_names: impl IntoIterator<Item = &'name str>,
) -> Option<AgentHarness> {
    let mut agent = None;
    for name in process_names {
        if name == AgentHarness::Codex.command() {
            return Some(AgentHarness::Codex);
        }
        if name == AgentHarness::ClaudeCode.command() {
            agent = Some(AgentHarness::ClaudeCode);
        }
    }
    agent
}

#[cfg(test)]
mod tests {
    use super::{QuitKeyInput, foreground_agent_from_process_names};
    use crate::agents::AgentHarness;

    fn classify(frame: &[u8]) -> QuitKeyInput {
        QuitKeyInput::from_frame(frame)
    }

    /// The keystrokes a frame read as Ctrl+Q's press stands for, and none for any other frame.
    fn quit_keystrokes(frame: &[u8], agent: AgentHarness) -> Vec<Vec<u8>> {
        match classify(frame) {
            QuitKeyInput::Press(press) => press.agent_quit_keystrokes(agent),
            QuitKeyInput::Release | QuitKeyInput::Other => Vec::new(),
        }
    }

    #[test]
    fn ctrl_q_quits_codex_with_ctrl_d_in_the_encoding_it_came_in() {
        for (frame, expected) in [
            (b"\x11".as_slice(), b"\x04".as_slice()),
            (b"\x1b[27;5;113~", b"\x1b[27;5;100~"),
            (b"\x1b[27;5;81~", b"\x1b[27;5;100~"),
            (b"\x1b[113;5u", b"\x1b[100;5u"),
            (b"\x1b[81;5u", b"\x1b[100;5u"),
            (b"\x1b[113;5:1u", b"\x1b[100;5u"),
            (b"\x1b[113;5:2u", b"\x1b[100;5u"),
            (b"\x1b[113;69u", b"\x1b[100;5u"),
            (b"\x1b[113:81;133:1u", b"\x1b[100;5u"),
        ] {
            assert_eq!(
                quit_keystrokes(frame, AgentHarness::Codex),
                [expected],
                "{}",
                frame.escape_ascii()
            );
        }
    }

    #[test]
    fn ctrl_q_quits_claude_code_with_ctrl_c_and_two_ctrl_d() {
        assert_eq!(
            quit_keystrokes(b"\x11", AgentHarness::ClaudeCode),
            [b"\x03", b"\x04", b"\x04"]
        );
        assert_eq!(
            quit_keystrokes(b"\x1b[113;5u", AgentHarness::ClaudeCode),
            [b"\x1b[99;5u".as_slice(), b"\x1b[100;5u", b"\x1b[100;5u"]
        );
    }

    #[test]
    fn a_kitty_release_of_ctrl_q_is_told_apart() {
        assert_eq!(classify(b"\x1b[113;5:3u"), QuitKeyInput::Release);
        assert_eq!(classify(b"\x1b[113;69:3u"), QuitKeyInput::Release);
    }

    #[test]
    fn other_keys_and_frames_with_more_than_ctrl_q_reach_the_program() {
        for frame in [
            b"q".as_slice(),
            b"\x11\x11",
            b"a\x11",
            b"\x04",
            b"\x1b\x11",
            b"\x1b[27;6;113~",
            b"\x1b[27;5;100~",
            b"\x1b[113u",
            b"\x1b[113;6u",
            b"\x1b[113;7u",
            b"\x1b[113;5:4u",
            b"\x1b[100;5u",
            b"\x1b[200~\x11\x1b[201~",
        ] {
            assert_eq!(
                classify(frame),
                QuitKeyInput::Other,
                "{}",
                frame.escape_ascii()
            );
        }
    }

    #[test]
    fn the_foreground_agent_is_any_member_named_after_one_preferring_codex() {
        assert_eq!(
            foreground_agent_from_process_names(["node", "codex"]),
            Some(AgentHarness::Codex)
        );
        assert_eq!(
            foreground_agent_from_process_names(["claude", "codex"]),
            Some(AgentHarness::Codex)
        );
        assert_eq!(
            foreground_agent_from_process_names(["claude", "rg"]),
            Some(AgentHarness::ClaudeCode)
        );
        assert_eq!(
            foreground_agent_from_process_names(["zsh", "node", "codex-wrapper"]),
            None
        );
        assert_eq!(foreground_agent_from_process_names([]), None);
    }
}
