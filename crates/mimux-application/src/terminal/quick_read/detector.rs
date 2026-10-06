use vte::{Params, Perform};

use super::TerminalQuickReadCandidate;

const PATH_TOKEN_BYTES_MAX: usize = 4 * 1024;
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
        std::mem::take(&mut self.collector.completed)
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
        if is_token_delimiter(character) {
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

    fn paths(candidates: Vec<TerminalQuickReadCandidate>) -> Vec<String> {
        candidates
            .into_iter()
            .map(|candidate| candidate.0)
            .collect()
    }

    #[test]
    fn paths_survive_chunk_boundaries_and_sgr_color_sequences() {
        let mut detector = TerminalPathDetector::new();

        assert_eq!(
            detector.advance(b"edited docs/\x1b[31msp"),
            Vec::<crate::terminal::quick_read::TerminalQuickReadCandidate>::new()
        );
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
