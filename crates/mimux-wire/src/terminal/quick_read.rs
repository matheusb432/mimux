//! Bounded quick-read candidate decoding from terminal VT output.

use mimux_models::terminal::is_path_token_delimiter;
use vte::{Params, Perform};

const TERMINAL_QUICK_READ_BATCH_CAPACITY: usize = 32;
const PATH_TOKEN_BYTES_MAX: usize = 4 * 1024;
const COMPLETED_CANDIDATES_MAX: usize = 32;

/// A path-shaped token extracted from terminal output.
#[derive(Debug, Eq, PartialEq)]
pub struct TerminalQuickReadCandidate(String);

impl TerminalQuickReadCandidate {
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Retains the newest distinct candidates in last-occurrence order, up to the batch capacity.
#[derive(Debug, Default)]
pub struct TerminalQuickReadBatch {
    candidates: Vec<TerminalQuickReadCandidate>,
}

impl TerminalQuickReadBatch {
    pub fn push(&mut self, candidate: TerminalQuickReadCandidate) {
        if let Some(index) = self.candidates.iter().position(|entry| *entry == candidate) {
            self.candidates.remove(index);
        } else if self.candidates.len() == TERMINAL_QUICK_READ_BATCH_CAPACITY {
            self.candidates.remove(0);
        }
        self.candidates.push(candidate);
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.candidates.is_empty()
    }
}

impl IntoIterator for TerminalQuickReadBatch {
    type Item = TerminalQuickReadCandidate;
    type IntoIter = std::vec::IntoIter<Self::Item>;

    fn into_iter(self) -> Self::IntoIter {
        self.candidates.into_iter()
    }
}

/// Incrementally extracts quick-read candidates from raw terminal output.
pub struct TerminalQuickReadIngestor {
    parser: vte::Parser,
    collector: PathTokenCollector,
}

impl TerminalQuickReadIngestor {
    #[must_use]
    pub fn new() -> Self {
        Self {
            parser: vte::Parser::new(),
            collector: PathTokenCollector::default(),
        }
    }

    /// Preserves parser state between chunks and returns only newly completed candidates.
    #[inline]
    pub fn ingest(&mut self, bytes: &[u8]) -> Vec<TerminalQuickReadCandidate> {
        self.parser.advance(&mut self.collector, bytes);
        std::mem::take(&mut self.collector.completed)
    }
}

impl Default for TerminalQuickReadIngestor {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Default)]
struct PathTokenCollector {
    current: String,
    completed: Vec<TerminalQuickReadCandidate>,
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
        if is_path_token_delimiter(character) {
            self.finish();
            return;
        }
        if self.overflowed {
            return;
        }
        if self.current.len().saturating_add(character.len_utf8()) > PATH_TOKEN_BYTES_MAX {
            self.current.clear();
            self.overflowed = true;
            return;
        }
        self.current.push(character);
    }

    fn finish(&mut self) {
        drop_sentence_full_stops(&mut self.current);
        if !self.overflowed && looks_like_file_path(&self.current) {
            if self.completed.len() == COMPLETED_CANDIDATES_MAX {
                self.completed.remove(0);
            }
            self.completed
                .push(TerminalQuickReadCandidate(std::mem::take(
                    &mut self.current,
                )));
        } else {
            self.current.clear();
        }
        self.overflowed = false;
    }
}

impl Perform for PathTokenCollector {
    fn print(&mut self, character: char) {
        self.push(character);
    }

    // ast-grep-ignore: execute-function-signature -- vte::Perform names this callback.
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

    fn csi_dispatch(
        &mut self,
        _params: &Params,
        _intermediates: &[u8],
        _ignore: bool,
        action: char,
    ) {
        if action != 'm' {
            self.finish();
        }
    }

    fn esc_dispatch(&mut self, _intermediates: &[u8], _ignore: bool, _byte: u8) {
        self.finish();
    }
}

/// Drops the full stops that end a sentence after a path, as
/// [`TerminalRowCells::path_token_at`](mimux_models::terminal::TerminalRowCells::path_token_at)
/// does, keeping those of `./`, `../`, and `..`.
fn drop_sentence_full_stops(token: &mut String) {
    while let [.., previous, b'.'] = token.as_bytes()
        && !matches!(previous, b'/' | b'.')
    {
        token.pop();
    }
}

fn looks_like_file_path(token: &str) -> bool {
    token.len() >= 3 && token.contains('.')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(candidates: Vec<TerminalQuickReadCandidate>) -> Vec<String> {
        candidates
            .into_iter()
            .map(|candidate| candidate.0)
            .collect()
    }

    #[test]
    fn batches_keep_the_newest_distinct_candidates_in_last_occurrence_order() {
        let mut batch = TerminalQuickReadBatch::default();
        for index in 0..=TERMINAL_QUICK_READ_BATCH_CAPACITY {
            batch.push(TerminalQuickReadCandidate(format!("{index}.md")));
        }
        batch.push(TerminalQuickReadCandidate("1.md".to_owned()));

        let mut expected = (2..=TERMINAL_QUICK_READ_BATCH_CAPACITY)
            .map(|index| format!("{index}.md"))
            .collect::<Vec<_>>();
        expected.push("1.md".to_owned());
        assert_eq!(
            batch
                .candidates
                .into_iter()
                .map(|candidate| candidate.0)
                .collect::<Vec<_>>(),
            expected
        );
    }

    #[test]
    fn paths_survive_chunk_boundaries_and_sgr_color_sequences() {
        let mut ingestor = TerminalQuickReadIngestor::new();

        assert_eq!(
            ingestor.ingest(b"edited docs/\x1b[31msp"),
            Vec::<crate::terminal::quick_read::TerminalQuickReadCandidate>::new()
        );
        assert_eq!(
            paths(ingestor.ingest(b"ec.md\x1b[0m\r\n")),
            ["docs/spec.md"]
        );
    }

    #[test]
    fn markdown_wrappers_and_source_locations_delimit_candidates() {
        let mut ingestor = TerminalQuickReadIngestor::new();

        assert_eq!(
            paths(ingestor.ingest(b"[spec](./docs/a.md:17), ~/notes.md; no.txt\n")),
            ["./docs/a.md", "~/notes.md", "no.txt"]
        );
    }

    #[test]
    fn a_full_stop_ending_a_sentence_is_left_out() {
        let mut ingestor = TerminalQuickReadIngestor::new();

        assert_eq!(
            paths(ingestor.ingest(b"I updated src/main.rs. Then notes.md.\r\nsee ../ and ./. \n")),
            ["src/main.rs", "notes.md", "../", "./."]
        );
    }

    #[test]
    fn windows_drive_prefix_does_not_split_the_path() {
        let mut ingestor = TerminalQuickReadIngestor::new();

        assert_eq!(
            paths(ingestor.ingest(br"updated C:\work\mimux\README.md ")),
            [r"C:\work\mimux\README.md"]
        );
    }

    #[test]
    fn cursor_control_does_not_join_unrelated_printable_tokens() {
        let mut ingestor = TerminalQuickReadIngestor::new();

        assert_eq!(
            paths(ingestor.ingest(b"before.md\x1b[2Jafter.md\n")),
            ["before.md", "after.md"]
        );
    }

    #[test]
    fn one_ingest_call_retains_only_the_newest_bounded_candidates() {
        let mut ingestor = TerminalQuickReadIngestor::new();
        let mut bytes = String::new();
        for index in 0..COMPLETED_CANDIDATES_MAX + 3 {
            bytes.push_str("file-");
            bytes.push_str(&index.to_string());
            bytes.push_str(".md ");
        }

        let paths = paths(ingestor.ingest(bytes.as_bytes()));

        assert_eq!(paths.len(), COMPLETED_CANDIDATES_MAX);
        assert_eq!(paths.first().map(String::as_str), Some("file-3.md"));
        assert_eq!(paths.last().map(String::as_str), Some("file-34.md"));
    }

    #[test]
    fn oversized_tokens_are_dropped_as_one_unit() {
        let mut ingestor = TerminalQuickReadIngestor::new();
        let mut bytes = vec![b'a'; PATH_TOKEN_BYTES_MAX + 1];
        bytes.extend_from_slice(b".md\nvalid.md\n");

        assert_eq!(paths(ingestor.ingest(&bytes)), ["valid.md"]);
    }
}
