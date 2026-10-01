//! Finds bells and desktop-notification requests in one pane's raw output.

use mimux_models::terminal_activity::TerminalNotification;

/// Keeps the start of a longer string sequence; notification text beyond it is dropped.
const SEQUENCE_BYTES_MAX: usize = 2048;
/// A program inside nested tmux servers may wrap a sequence in passthrough more than once.
const PASSTHROUGH_DEPTH_MAX: u8 = 2;
const TMUX_PASSTHROUGH_PREFIX: &[u8] = b"tmux;";

const BEL: u8 = 0x07;
const CAN: u8 = 0x18;
const SUB: u8 = 0x1a;
const ESC: u8 = 0x1b;

/// The signals that the scanned bytes completed.
#[derive(Debug, Default, Eq, PartialEq)]
pub(super) struct TerminalSignals {
    pub(super) bell: bool,
    /// The last completed notification request.
    pub(super) notification: Option<TerminalNotification>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum ScanState {
    #[default]
    Ground,
    Escape,
    OperatingSystemCommand,
    DeviceControlString,
    DeviceControlStringEscape,
    /// SOS, PM, and APC strings, which never carry signals.
    IgnoredString,
}

/// Scans one pane's output incrementally, carrying an unfinished sequence between chunks.
///
/// Only a BEL outside every string sequence counts as a bell, so the BEL that terminates a
/// title update does not.
#[derive(Debug, Default)]
pub(super) struct TerminalSignalScanner {
    state: ScanState,
    sequence: Vec<u8>,
    passthrough_depth: u8,
}

impl TerminalSignalScanner {
    pub(super) fn scan(&mut self, bytes: &[u8]) -> TerminalSignals {
        let mut signals = TerminalSignals::default();
        for &byte in bytes {
            self.advance(byte, &mut signals);
        }
        signals
    }

    fn advance(&mut self, byte: u8, signals: &mut TerminalSignals) {
        if matches!(byte, CAN | SUB) {
            self.enter(ScanState::Ground);
            return;
        }
        match self.state {
            ScanState::Ground => match byte {
                BEL => signals.bell = true,
                ESC => self.enter(ScanState::Escape),
                _ => {}
            },
            ScanState::Escape => self.advance_escape(byte, signals),
            ScanState::OperatingSystemCommand => {
                self.advance_operating_system_command(byte, signals);
            }
            ScanState::DeviceControlString if byte == ESC => {
                self.state = ScanState::DeviceControlStringEscape;
            }
            ScanState::DeviceControlString => self.collect(byte),
            ScanState::DeviceControlStringEscape if byte == b'\\' => {
                self.dispatch_device_control_string(signals);
                self.enter(ScanState::Ground);
            }
            ScanState::DeviceControlStringEscape => {
                // Like tmux, keep the byte after an ESC, so a doubled ESC is a literal one.
                self.collect(byte);
                self.state = ScanState::DeviceControlString;
            }
            ScanState::IgnoredString if byte == ESC => self.enter(ScanState::Escape),
            ScanState::IgnoredString => {}
        }
    }

    fn advance_escape(&mut self, byte: u8, signals: &mut TerminalSignals) {
        match byte {
            // Control characters execute inside an escape sequence without ending it.
            BEL => signals.bell = true,
            ESC => {}
            b']' => self.enter(ScanState::OperatingSystemCommand),
            b'P' => self.enter(ScanState::DeviceControlString),
            b'X' | b'^' | b'_' => self.enter(ScanState::IgnoredString),
            _ => self.enter(ScanState::Ground),
        }
    }

    fn advance_operating_system_command(&mut self, byte: u8, signals: &mut TerminalSignals) {
        match byte {
            BEL => {
                self.dispatch_operating_system_command(signals);
                self.enter(ScanState::Ground);
            }
            ESC => {
                self.dispatch_operating_system_command(signals);
                self.enter(ScanState::Escape);
            }
            0x00..=0x1f => {}
            _ => self.collect(byte),
        }
    }

    fn enter(&mut self, state: ScanState) {
        self.state = state;
        self.sequence.clear();
    }

    fn collect(&mut self, byte: u8) {
        if self.sequence.len() < SEQUENCE_BYTES_MAX {
            self.sequence.push(byte);
        }
    }

    fn dispatch_operating_system_command(&self, signals: &mut TerminalSignals) {
        if let Some(notification) = notification_request(&self.sequence) {
            signals.notification = Some(notification);
        }
    }

    fn dispatch_device_control_string(&self, signals: &mut TerminalSignals) {
        let Some(wrapped) = self.sequence.strip_prefix(TMUX_PASSTHROUGH_PREFIX) else {
            return;
        };
        if self.passthrough_depth == PASSTHROUGH_DEPTH_MAX {
            return;
        }
        let unwrapped = Self {
            passthrough_depth: self.passthrough_depth + 1,
            ..Self::default()
        }
        .scan(wrapped);
        signals.bell |= unwrapped.bell;
        if unwrapped.notification.is_some() {
            signals.notification = unwrapped.notification;
        }
    }
}

/// Reads an OSC 9 (`9;message`) or OSC 777 (`777;notify;title;body`) notification request.
fn notification_request(command: &[u8]) -> Option<TerminalNotification> {
    let separator = command.iter().position(|byte| *byte == b';')?;
    let arguments = String::from_utf8_lossy(&command[separator + 1..]);
    match &command[..separator] {
        b"9" => {
            // ConEmu and Windows Terminal extend OSC 9 with numeric subcommands, such as
            // `9;4;…` for progress, which are not notifications.
            let first = arguments.split(';').next().unwrap_or_default();
            if !first.is_empty() && first.bytes().all(|byte| byte.is_ascii_digit()) {
                return None;
            }
            TerminalNotification::from_text("", &arguments)
        }
        b"777" => {
            let fields = arguments.strip_prefix("notify;")?;
            let (title, body) = fields.split_once(';').unwrap_or((fields, ""));
            TerminalNotification::from_text(title, body)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scan(chunks: &[&[u8]]) -> TerminalSignals {
        let mut scanner = TerminalSignalScanner::default();
        let mut signals = TerminalSignals::default();
        for chunk in chunks {
            let chunk_signals = scanner.scan(chunk);
            signals.bell |= chunk_signals.bell;
            signals.notification = chunk_signals.notification.or(signals.notification);
        }
        signals
    }

    fn notified(text: &str) -> TerminalSignals {
        TerminalSignals {
            bell: false,
            notification: Some(TerminalNotification::from_text("", text).unwrap()),
        }
    }

    #[test]
    fn only_a_bell_outside_string_sequences_rings() {
        let bell = TerminalSignals {
            bell: true,
            notification: None,
        };
        assert_eq!(scan(&[b"done\x07"]), bell);
        assert_eq!(scan(&[b"\x1b[31m\x07\x1b[0m"]), bell);
        for silent in [
            &b"plain output\r\n"[..],
            b"\x1b]0;title\x07",
            b"\x1b]2;title\x1b\\",
            b"\x1b_Gpayload\x07still apc\x1b\\",
            b"\x1bPq#0\x07sixel\x1b\\",
            b"\x1b]0;unterminated",
        ] {
            assert_eq!(scan(&[silent]), TerminalSignals::default());
        }
        assert_eq!(scan(&[b"\x1b]0;aborted\x18\x07"]), bell);
    }

    #[test]
    fn notification_requests_carry_their_text() {
        assert_eq!(
            scan(&[b"\x1b]9;Tests passed\x07"]),
            notified("Tests passed")
        );
        assert_eq!(
            scan(&[b"\x1b]9;3 tests failed\x1b\\"]),
            notified("3 tests failed")
        );
        assert_eq!(
            scan(&[b"\x1b]777;notify;Build;done; all green\x07"]),
            TerminalSignals {
                bell: false,
                notification: TerminalNotification::from_text("Build", "done; all green"),
            }
        );
        for ignored in [
            &b"\x1b]9;4;3;\x07"[..],
            b"\x1b]9;9;/home\x07",
            b"\x1b]777;preexec\x07",
            b"\x1b]99;;hello\x1b\\",
            b"\x1b]9; \x07",
        ] {
            assert_eq!(scan(&[ignored]), TerminalSignals::default());
        }
    }

    #[test]
    fn sequences_complete_across_chunks_and_tmux_passthrough() {
        assert_eq!(
            scan(&[b"\x1b]777;notify;Bu", b"ild;done\x1b", b"\\"]),
            TerminalSignals {
                bell: false,
                notification: TerminalNotification::from_text("Build", "done"),
            }
        );
        assert_eq!(
            scan(&[b"\x1bPtmux;\x1b\x1b]9;wrapped\x07\x1b\\"]),
            notified("wrapped")
        );
        assert_eq!(
            scan(&[b"\x1bPtmux;\x07\x1b\\"]),
            TerminalSignals {
                bell: true,
                notification: None,
            }
        );
        assert_eq!(
            scan(&[b"\x1bPtmux;\x1b\x1bPtmux;\x1b\x1b\x1b\x1b]9;twice\x07\x1b\x1b\\\x1b\\"]),
            notified("twice")
        );
    }

    #[test]
    fn oversized_sequences_keep_their_start() {
        let mut request = b"\x1b]9;".to_vec();
        request.extend(std::iter::repeat_n(b'x', SEQUENCE_BYTES_MAX * 2));
        request.push(BEL);
        let signals = scan(&[&request]);
        let text = signals.notification.unwrap().to_string();
        assert!(text.starts_with("xxx"));
        assert!(text.ends_with('\u{2026}'));
    }
}
