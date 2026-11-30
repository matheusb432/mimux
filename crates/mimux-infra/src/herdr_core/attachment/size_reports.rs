//! In-band size reports (mode 2048): herdr-core tells programs its terminals support them and
//! leaves sending them to viewers, yet a program that turns them on, as Neovim does, ignores
//! SIGWINCH, and a viewer such as the browser's xterm sends none. The attachment sends them
//! instead, with the size the terminal has, which may be another viewer's.

use mimux_models::terminal::dimensions::TerminalDimensions;
use serde::Deserialize;
use serde_json::Value;

use super::super::frame::FrameChannel;

const SIZE_REPORT_MODE: u32 = 2048;
/// Bounds one event line; herdr-core's are far shorter.
const EVENT_LINE_BYTES_MAX: usize = 1 << 20;

/// The report of `size`, in pixels too when a viewer's `cell` width and height are known.
pub(super) fn size_report(size: TerminalDimensions, cell: Option<[u32; 2]>) -> Vec<u8> {
    let (columns, rows) = (u32::from(size.columns()), u32::from(size.rows()));
    let [cell_width, cell_height] = cell.unwrap_or_default();
    format!(
        "\x1b[48;{rows};{columns};{};{}t",
        rows.saturating_mul(cell_height),
        columns.saturating_mul(cell_width)
    )
    .into_bytes()
}

/// The parameters read so far of a private CSI sequence.
#[derive(Debug, Default)]
struct PrivateParameters {
    current: u32,
    earlier_name_size_reports: bool,
}

impl PrivateParameters {
    fn with_digit(self, digit: u8) -> Self {
        Self {
            current: self
                .current
                .saturating_mul(10)
                .saturating_add(u32::from(digit - b'0')),
            ..self
        }
    }

    fn with_separator(self) -> Self {
        Self {
            current: 0,
            earlier_name_size_reports: self.name_size_reports(),
        }
    }

    fn name_size_reports(&self) -> bool {
        self.earlier_name_size_reports || self.current == SIZE_REPORT_MODE
    }
}

#[derive(Debug, Default)]
enum Scan {
    #[default]
    Ground,
    Escape,
    Introducer,
    Private(PrivateParameters),
}

/// Whether the program of a terminal asked for size reports, read from its output.
#[derive(Debug, Default)]
pub(super) struct SizeReportMode {
    scan: Scan,
    enabled: bool,
}

impl SizeReportMode {
    pub(super) fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Reads the terminal's next `output` and returns whether it asks for reports, which the
    /// mode answers with a report at once.
    pub(super) fn observe(&mut self, output: &[u8]) -> bool {
        let mut asked = false;
        for &byte in output {
            self.scan = match (std::mem::take(&mut self.scan), byte) {
                (_, 0x1b) => Scan::Escape,
                (Scan::Escape, b'[') => Scan::Introducer,
                (Scan::Escape, b'c') => {
                    self.enabled = false;
                    asked = false;
                    Scan::Ground
                }
                (Scan::Introducer, b'?') => Scan::Private(PrivateParameters::default()),
                (Scan::Private(parameters), b'0'..=b'9') => {
                    Scan::Private(parameters.with_digit(byte))
                }
                (Scan::Private(parameters), b';') => Scan::Private(parameters.with_separator()),
                (Scan::Private(parameters), b'h' | b'l') if parameters.name_size_reports() => {
                    self.enabled = byte == b'h';
                    asked = self.enabled;
                    Scan::Ground
                }
                _ => Scan::Ground,
            };
        }
        asked
    }
}

#[derive(Deserialize)]
struct ReportedSize {
    cols: u32,
    rows: u32,
}

impl ReportedSize {
    fn dimensions(&self) -> Option<TerminalDimensions> {
        TerminalDimensions::try_new(self.cols, self.rows).ok()
    }
}

/// The subscription's own result, and the snapshot a subscriber that fell behind receives.
#[derive(Deserialize)]
struct SizeSnapshot {
    seq: u64,
    terminals: Vec<ReportedSize>,
}

impl SizeSnapshot {
    fn dimensions(&self) -> Option<TerminalDimensions> {
        self.terminals.first()?.dimensions()
    }
}

#[derive(Deserialize)]
struct SizeNotification {
    method: String,
    #[serde(default)]
    params: Value,
}

#[derive(Deserialize)]
struct SizeEvent {
    seq: u64,
    #[serde(rename = "type")]
    event_type: String,
    #[serde(default)]
    data: Value,
}

/// The size of one terminal, kept current by a subscription to its events.
#[derive(Debug)]
pub(super) struct SizeWatch {
    channel: FrameChannel,
    seq: u64,
    size: Option<TerminalDimensions>,
    /// The start of a line whose end has not arrived.
    line: Vec<u8>,
}

impl SizeWatch {
    /// Starts from the result of an `events.subscribe` call for one terminal; none when it
    /// names no channel or is no snapshot.
    pub(super) fn from_subscription(result: &Value) -> Option<Self> {
        let channel = FrameChannel::from_reply(result)?;
        let snapshot = SizeSnapshot::deserialize(result).ok()?;
        Some(Self {
            channel,
            seq: snapshot.seq,
            size: snapshot.dimensions(),
            line: Vec::new(),
        })
    }

    pub(super) fn channel(&self) -> FrameChannel {
        self.channel
    }

    pub(super) fn size(&self) -> Option<TerminalDimensions> {
        self.size
    }

    /// Reads the subscription's next `bytes` and returns whether the terminal's size changed.
    pub(super) fn receive(&mut self, bytes: &[u8]) -> bool {
        let before = self.size;
        for piece in bytes.split_inclusive(|byte| *byte == b'\n') {
            if self.line.len() + piece.len() > EVENT_LINE_BYTES_MAX {
                self.line.clear();
                continue;
            }
            self.line.extend_from_slice(piece);
            if piece.ends_with(b"\n") {
                self.take_line();
            }
        }
        self.size != before
    }

    fn take_line(&mut self) {
        let line = std::mem::take(&mut self.line);
        if let Err(error) = self.apply(&line) {
            tracing::warn!(%error, "herdr-core sent a size event that does not decode");
        }
    }

    fn apply(&mut self, line: &[u8]) -> Result<(), serde_json::Error> {
        let notification: SizeNotification = serde_json::from_slice(line)?;
        match notification.method.as_str() {
            "event" => {
                let event: SizeEvent = serde_json::from_value(notification.params)?;
                if event.event_type == "size" && event.seq > self.seq {
                    let size: ReportedSize = serde_json::from_value(event.data)?;
                    self.seq = event.seq;
                    self.size = size.dimensions();
                }
            }
            "missed" => {
                let snapshot: SizeSnapshot = serde_json::from_value(notification.params)?;
                self.seq = snapshot.seq;
                self.size = snapshot.dimensions();
            }
            _ => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dimensions(columns: u32, rows: u32) -> TerminalDimensions {
        TerminalDimensions::try_new(columns, rows).unwrap()
    }

    #[test]
    fn a_report_names_rows_before_columns_and_pixels_once_the_cell_is_known() {
        assert_eq!(size_report(dimensions(62, 19), None), b"\x1b[48;19;62;0;0t");
        assert_eq!(
            size_report(dimensions(62, 19), Some([9, 18])),
            b"\x1b[48;19;62;342;558t"
        );
    }

    #[test]
    fn a_program_asks_for_reports_alone_among_other_modes_and_across_chunks() {
        for chunks in [
            &[&b"text\x1b[?2048h"[..]][..],
            &[b"\x1b[?1004;2048;2004h"],
            &[b"\x1b", b"[?20", b"48", b"h"],
            &[b"\x1b[?2048l\x1b[?2048h"],
        ] {
            let mut mode = SizeReportMode::default();
            let asked = chunks
                .iter()
                .map(|chunk| mode.observe(chunk))
                .fold(false, std::ops::BitOr::bitor);

            assert!(asked && mode.is_enabled(), "{chunks:?}");
        }
    }

    #[test]
    fn a_program_that_names_another_mode_or_only_asks_about_it_takes_no_reports() {
        for output in [
            &b"\x1b[?204h\x1b[?20480h\x1b[2048h"[..],
            b"\x1b[?2048$p\x1b[?2048;2$y",
            b"\x1b[?2048\x1b[?1004h",
            b"[?2048h",
        ] {
            let mut mode = SizeReportMode::default();

            assert!(!mode.observe(output) && !mode.is_enabled(), "{output:?}");
        }
    }

    #[test]
    fn turning_reports_off_or_resetting_the_terminal_ends_them() {
        for end in [&b"\x1b[?2048l"[..], b"\x1b[?1004;2048l", b"\x1bc"] {
            let mut mode = SizeReportMode::default();
            mode.observe(b"\x1b[?2048h");

            assert!(!mode.observe(end) && !mode.is_enabled(), "{end:?}");
        }
    }

    fn watch() -> SizeWatch {
        SizeWatch::from_subscription(&serde_json::json!({
            "channel": 3, "seq": 5, "terminals": [{"cols": 200, "rows": 120}]
        }))
        .unwrap()
    }

    fn event(seq: u64, event_type: &str, data: &str) -> Vec<u8> {
        format!(
            "{{\"jsonrpc\":\"2.0\",\"method\":\"event\",\"params\":{{\"data\":{data},\"seq\":{seq},\"terminal\":\"t1\",\"type\":\"{event_type}\"}}}}\n"
        )
        .into_bytes()
    }

    #[test]
    fn size_events_change_the_size_and_other_events_do_not() {
        let mut watch = watch();
        assert_eq!(watch.size(), Some(dimensions(200, 120)));

        assert!(!watch.receive(&event(6, "title", r#"{"title":"nvim"}"#)));
        assert!(watch.receive(&event(7, "size", r#"{"cols":62,"rows":40}"#)));
        assert_eq!(watch.size(), Some(dimensions(62, 40)));
        assert!(!watch.receive(&event(7, "size", r#"{"cols":80,"rows":24}"#)));
        assert!(!watch.receive(b"not json\n"));
        assert_eq!(watch.size(), Some(dimensions(62, 40)));
    }

    #[test]
    fn events_arrive_in_pieces_and_several_at_once() {
        let mut watch = watch();
        let events = [
            event(6, "size", r#"{"cols":62,"rows":40}"#),
            event(7, "size", r#"{"cols":62,"rows":19}"#),
        ]
        .concat();
        let (start, rest) = events.split_at(events.len() / 3);

        assert!(!watch.receive(start));
        assert!(watch.receive(rest));
        assert_eq!(watch.size(), Some(dimensions(62, 19)));
    }

    #[test]
    fn a_missed_snapshot_replaces_the_size() {
        let mut watch = watch();

        assert!(watch.receive(
            b"{\"jsonrpc\":\"2.0\",\"method\":\"missed\",\"params\":{\"seq\":40,\"terminals\":[{\"cols\":80,\"rows\":24}]}}\n"
        ));
        assert_eq!(watch.size(), Some(dimensions(80, 24)));
        assert!(!watch.receive(&event(40, "size", r#"{"cols":62,"rows":40}"#)));
    }
}
