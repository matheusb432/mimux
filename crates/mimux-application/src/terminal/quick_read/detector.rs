use std::collections::VecDeque;

use vte::{Params, Perform};

use super::TerminalQuickReadCandidate;

const PATH_TOKEN_BYTES_MAX: usize = 4 * 1024;
const PATH_TOKEN_FRAGMENTS_MAX: usize = 128;
const COMPLETED_CANDIDATES_MAX: usize = 32;

pub(super) struct TerminalPathDetector {
    parser: vte::Parser,
    collector: PathTokenCollector,
}

impl TerminalPathDetector {
    pub(super) fn new() -> Self {
        Self {
            parser: vte::Parser::new(),
            collector: PathTokenCollector::default(),
        }
    }

    pub(super) fn advance(&mut self, bytes: &[u8]) -> Vec<TerminalQuickReadCandidate> {
        self.parser.advance(&mut self.collector, bytes);
        self.collector.completed.drain(..).collect()
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
struct CursorPosition {
    row: u16,
    column: u16,
}

#[derive(Default)]
struct PathTokenCollector {
    current: String,
    fragment_ends: Vec<usize>,
    completed: VecDeque<TerminalQuickReadCandidate>,
    cursor_position: Option<CursorPosition>,
    overflowed: bool,
}

impl PathTokenCollector {
    fn push(&mut self, character: char) {
        if character == ':'
            && self.current.len() == 1
            && self.current.as_bytes()[0].is_ascii_alphabetic()
        {
            self.current.push(character);
            return;
        }
        if is_token_delimiter(character) {
            self.finish();
            return;
        }
        if self.overflowed {
            return;
        }
        if self.current.len().saturating_add(character.len_utf8()) > PATH_TOKEN_BYTES_MAX {
            self.overflow();
            return;
        }
        self.current.push(character);
    }

    fn finish(&mut self) {
        self.cursor_position = None;
        if self.overflowed {
            self.current.clear();
            self.fragment_ends.clear();
            self.overflowed = false;
            return;
        }

        if let Some(candidate) = self.take_candidate() {
            self.complete(candidate);
        }
    }

    fn take_candidate(&mut self) -> Option<TerminalQuickReadCandidate> {
        let current = std::mem::take(&mut self.current);
        let fragment_ends = std::mem::take(&mut self.fragment_ends);
        let fallbacks = fallback_fragments(&current, fragment_ends);

        let preferred = looks_like_file_path(&current).then_some(current);
        if preferred.is_none() && fallbacks.is_empty() {
            return None;
        }
        Some(TerminalQuickReadCandidate {
            preferred,
            fallbacks,
        })
    }

    fn complete(&mut self, candidate: TerminalQuickReadCandidate) {
        if self.completed.len() == COMPLETED_CANDIDATES_MAX {
            self.completed.pop_front();
        }
        self.completed.push_back(candidate);
    }

    fn position_cursor(&mut self, position: CursorPosition) {
        if self.overflowed {
            return;
        }
        let continues_wrapped_token = !self.current.is_empty()
            && self.cursor_position.is_some_and(|previous| {
                position.row == previous.row.saturating_add(1) && position.column == previous.column
            });

        if continues_wrapped_token {
            self.checkpoint_fragment();
        } else {
            self.finish();
        }
        self.cursor_position = Some(position);
    }

    fn checkpoint_fragment(&mut self) {
        if self.overflowed || self.fragment_ends.last() == Some(&self.current.len()) {
            return;
        }
        if self.fragment_ends.len() + 1 >= PATH_TOKEN_FRAGMENTS_MAX {
            self.overflow();
            return;
        }
        self.fragment_ends.push(self.current.len());
    }

    fn overflow(&mut self) {
        self.current.clear();
        self.fragment_ends.clear();
        self.cursor_position = None;
        self.overflowed = true;
    }
}

fn fallback_fragments(current: &str, fragment_ends: Vec<usize>) -> Vec<String> {
    if fragment_ends.is_empty() {
        return Vec::new();
    }
    let mut fallbacks = Vec::new();
    let mut start = 0;
    for end in fragment_ends
        .into_iter()
        .chain(std::iter::once(current.len()))
    {
        push_unique_path(&mut fallbacks, &current[start..end]);
        start = end;
    }
    fallbacks
}

fn push_unique_path(candidates: &mut Vec<String>, path: &str) {
    if looks_like_file_path(path)
        && !candidates
            .iter()
            .any(|candidate| candidate.as_str() == path)
    {
        candidates.push(path.to_owned());
    }
}

impl Perform for PathTokenCollector {
    fn print(&mut self, character: char) {
        self.push(character);
    }

    fn execute(&mut self, _byte: u8) {
        self.finish();
    }

    fn hook(&mut self, _params: &Params, _intermediates: &[u8], _ignore: bool, _action: char) {
        self.finish();
    }

    fn unhook(&mut self) {
        self.finish();
    }

    fn osc_dispatch(&mut self, _params: &[&[u8]], _bell_terminated: bool) {
        self.finish();
    }

    fn csi_dispatch(&mut self, params: &Params, intermediates: &[u8], ignore: bool, action: char) {
        if action == 'm' {
            return;
        }
        if let Some(position) = absolute_cursor_position(params, intermediates, ignore, action) {
            self.position_cursor(position);
        } else {
            self.finish();
        }
    }

    fn esc_dispatch(&mut self, _intermediates: &[u8], _ignore: bool, _byte: u8) {
        self.finish();
    }
}

fn absolute_cursor_position(
    params: &Params,
    intermediates: &[u8],
    ignore: bool,
    action: char,
) -> Option<CursorPosition> {
    if ignore || !intermediates.is_empty() || !matches!(action, 'H' | 'f') {
        return None;
    }
    let mut params = params.iter();
    let row = single_parameter(params.next()?)?;
    let column = single_parameter(params.next()?)?;
    if params.next().is_some() {
        return None;
    }
    Some(CursorPosition {
        row: row.max(1),
        column: column.max(1),
    })
}

fn single_parameter(parameter: &[u16]) -> Option<u16> {
    (parameter.len() == 1).then_some(parameter[0])
}

fn is_token_delimiter(character: char) -> bool {
    character.is_whitespace()
        || matches!(
            character,
            '"' | '\''
                | '`'
                | '('
                | ')'
                | '['
                | ']'
                | '{'
                | '}'
                | '<'
                | '>'
                | ','
                | ';'
                | ':'
                | '='
                | '|'
        )
}

fn looks_like_file_path(token: &str) -> bool {
    token.len() >= 3 && token.contains('.')
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::quick_read::benchmark_support::{
        EXPECTED_PATH, MAIN_PANE_PATH, TMUX_POPUP_WRAPPED_PATH,
    };

    fn paths(candidates: Vec<TerminalQuickReadCandidate>) -> Vec<String> {
        candidates
            .into_iter()
            .filter_map(|candidate| candidate.preferred)
            .collect()
    }

    fn paths_for_chunks<'bytes>(chunks: impl IntoIterator<Item = &'bytes [u8]>) -> Vec<String> {
        let mut detector = TerminalPathDetector::new();
        chunks
            .into_iter()
            .flat_map(|bytes| paths(detector.advance(bytes)))
            .collect()
    }

    fn adversarial_fragment(row: usize) -> &'static str {
        if row == PATH_TOKEN_FRAGMENTS_MAX + 5 {
            "tail.md"
        } else {
            "x"
        }
    }

    #[test]
    fn attached_tmux_popup_reassembles_a_cursor_addressed_wrapped_path() {
        assert_eq!(paths_for_chunks([TMUX_POPUP_WRAPPED_PATH]), [EXPECTED_PATH]);
    }

    #[test]
    fn attached_tmux_popup_path_is_chunk_boundary_invariant() {
        for split in 0..=TMUX_POPUP_WRAPPED_PATH.len() {
            assert_eq!(
                paths_for_chunks([
                    &TMUX_POPUP_WRAPPED_PATH[..split],
                    &TMUX_POPUP_WRAPPED_PATH[split..],
                ]),
                [EXPECTED_PATH],
                "split at byte {split}"
            );
        }

        assert_eq!(
            paths_for_chunks(TMUX_POPUP_WRAPPED_PATH.chunks(1)),
            [EXPECTED_PATH]
        );
    }

    #[test]
    fn main_pane_path_remains_unchanged() {
        assert_eq!(paths_for_chunks([MAIN_PANE_PATH]), [EXPECTED_PATH]);
    }

    #[test]
    fn paths_survive_chunk_boundaries_and_sgr_color_sequences() {
        let mut detector = TerminalPathDetector::new();

        assert!(detector.advance(b"edited docs/\x1b[31msp").is_empty());
        assert_eq!(
            paths(detector.advance(b"ec.md\x1b[0m\r\n")),
            ["docs/spec.md"]
        );
    }

    #[test]
    fn markdown_wrappers_and_source_locations_delimit_candidates() {
        let mut detector = TerminalPathDetector::new();

        assert_eq!(
            paths(detector.advance(b"[spec](./docs/a.md:17), ~/notes.md; no.txt\n")),
            ["./docs/a.md", "~/notes.md", "no.txt"]
        );
    }

    #[test]
    fn windows_drive_prefix_does_not_split_the_path() {
        let mut detector = TerminalPathDetector::new();

        assert_eq!(
            paths(detector.advance(br"updated C:\work\mimux\README.md ")),
            [r"C:\work\mimux\README.md"]
        );
    }

    #[test]
    fn cursor_control_does_not_join_unrelated_printable_tokens() {
        let mut detector = TerminalPathDetector::new();

        assert_eq!(
            paths(detector.advance(b"before.md\x1b[2Jafter.md\n")),
            ["before.md", "after.md"]
        );
    }

    #[test]
    fn cursor_addressed_fragments_cross_the_boundary_as_one_bounded_observation() {
        let mut detector = TerminalPathDetector::new();

        let mut candidates =
            detector.advance(b"\x1b[1;1Hbefore.md\x1b[2;1Hafter.md\x1b[3;1H\x1b[?25l");

        assert_eq!(candidates.len(), 1);
        let candidate = candidates.remove(0);
        assert_eq!(candidate.preferred.as_deref(), Some("before.mdafter.md"));
        assert_eq!(candidate.fallbacks, ["before.md", "after.md"]);
    }

    #[test]
    fn excessive_cursor_fragments_are_dropped_as_one_unit() {
        let mut detector = TerminalPathDetector::new();
        let mut bytes = Vec::new();
        for row in 1..=PATH_TOKEN_FRAGMENTS_MAX + 5 {
            let fragment = adversarial_fragment(row);
            bytes.extend_from_slice(format!("\x1b[{row};1H{fragment}").as_bytes());
        }
        bytes.extend_from_slice(b"\x1b[?25lvalid.md\n");

        assert_eq!(paths(detector.advance(&bytes)), ["valid.md"]);
    }

    #[test]
    fn one_ingest_call_retains_only_the_newest_bounded_candidates() {
        let mut detector = TerminalPathDetector::new();
        let mut bytes = String::new();
        for index in 0..COMPLETED_CANDIDATES_MAX + 3 {
            bytes.push_str("file-");
            bytes.push_str(&index.to_string());
            bytes.push_str(".md ");
        }

        let paths = paths(detector.advance(bytes.as_bytes()));

        assert_eq!(paths.len(), COMPLETED_CANDIDATES_MAX);
        assert_eq!(paths.first().map(String::as_str), Some("file-3.md"));
        assert_eq!(paths.last().map(String::as_str), Some("file-34.md"));
    }

    #[test]
    fn oversized_tokens_are_dropped_as_one_unit() {
        let mut detector = TerminalPathDetector::new();
        let mut bytes = vec![b'a'; PATH_TOKEN_BYTES_MAX + 1];
        bytes.extend_from_slice(b".md\nvalid.md\n");

        assert_eq!(paths(detector.advance(&bytes)), ["valid.md"]);
    }
}
