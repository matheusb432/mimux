//! The path-shaped token under one cell of a terminal row, which a session's machine resolves to
//! a file or folder there.

use std::{ffi::OsStr, ops::Range, path::Path};

use thiserror::Error;

use crate::files::FilePathSuffix;

/// Bounds a row well past the widest grid a desktop window shows.
const TERMINAL_ROW_CELLS_MAX: usize = 2048;
/// Bounds one cell's grapheme, which combining marks and emoji sequences lengthen.
const TERMINAL_CELL_TEXT_BYTES_MAX: usize = 64;

/// A cell of a terminal's grid, counted from zero as the session's tmux client draws it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TerminalCell {
    pub column: u16,
    pub row: u16,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TerminalPathKind {
    File,
    Directory,
}

/// Whether `character` ends a path-shaped token in terminal text, as shell quoting, Markdown
/// links, and `path:line` source locations around a path do.
#[must_use]
pub fn is_path_token_delimiter(character: char) -> bool {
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

/// A terminal row's cells in column order, each holding the text it shows: a space for a blank
/// cell and an empty string for the second column of a wide character.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TerminalRowCells(Vec<String>);

impl TerminalRowCells {
    pub fn try_new(cells: Vec<String>) -> Result<Self, TerminalRowCellsError> {
        if cells.len() > TERMINAL_ROW_CELLS_MAX {
            return Err(TerminalRowCellsError::TooWide);
        }
        if cells.iter().any(|cell| {
            cell.len() > TERMINAL_CELL_TEXT_BYTES_MAX || cell.chars().any(char::is_control)
        }) {
            return Err(TerminalRowCellsError::InvalidCell);
        }
        Ok(Self(cells))
    }

    #[must_use]
    pub fn into_cells(self) -> Vec<String> {
        self.0
    }

    /// The path-shaped token covering `column`, or none when that cell shows a delimiter or lies
    /// past the row. A full stop ending the token, as one ending a sentence, is not part of it.
    #[must_use]
    pub fn path_token_at(&self, column: u16) -> Option<TerminalPathToken> {
        let cells = &self.0;
        let is_token = |cell: &str| !cell.is_empty() && !cell.chars().any(is_path_token_delimiter);
        let mut anchor = usize::from(column);
        if anchor >= cells.len() {
            return None;
        }
        while cells[anchor].is_empty() {
            anchor = anchor.checked_sub(1)?;
        }
        if !is_token(&cells[anchor]) {
            return None;
        }
        let mut start = anchor;
        let mut index = anchor;
        while index > 0 {
            let previous = &cells[index - 1];
            index -= 1;
            if previous.is_empty() {
                continue;
            }
            if !is_token(previous) {
                break;
            }
            start = index;
        }
        let mut end = anchor + 1;
        while end < cells.len() && (cells[end].is_empty() || is_token(&cells[end])) {
            end += 1;
        }
        while end - start > 1
            && cells[end - 1] == "."
            && !matches!(cells[end - 2].as_str(), "/" | ".")
        {
            end -= 1;
        }
        if anchor >= end {
            return None;
        }
        let columns = u16::try_from(start).ok()?..u16::try_from(end).ok()?;
        Some(TerminalPathToken {
            text: cells[start..end].concat(),
            columns,
        })
    }
}

#[derive(Debug, Error)]
pub enum TerminalRowCellsError {
    #[error("a terminal row has at most {TERMINAL_ROW_CELLS_MAX} cells")]
    TooWide,
    #[error(
        "a terminal cell holds at most {TERMINAL_CELL_TEXT_BYTES_MAX} bytes and no control characters"
    )]
    InvalidCell,
}

/// A path-shaped token and the row's columns it covers.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TerminalPathToken {
    text: String,
    columns: Range<u16>,
}

impl TerminalPathToken {
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// The token's columns, ending before the first column after it.
    #[must_use]
    pub fn columns(&self) -> Range<u16> {
        self.columns.clone()
    }

    /// The file this token names without saying where it lies, as agents name a file they
    /// changed by its name alone: plain names, the last ending in an extension with a letter, so
    /// numbers such as `3.6` and words name no file.
    #[must_use]
    pub fn file_path_suffix(&self) -> Option<FilePathSuffix> {
        let path = Path::new(&self.text);
        let has_lettered_extension = path
            .extension()
            .and_then(OsStr::to_str)
            .is_some_and(|extension| extension.chars().any(char::is_alphabetic));
        if !has_lettered_extension || self.text.ends_with('/') {
            return None;
        }
        FilePathSuffix::try_new(path.to_path_buf()).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(text: &str) -> TerminalRowCells {
        TerminalRowCells::try_new(text.chars().map(String::from).collect()).unwrap()
    }

    fn token(row: &TerminalRowCells, column: u16) -> Option<(String, Range<u16>)> {
        row.path_token_at(column)
            .map(|token| (token.as_str().to_owned(), token.columns()))
    }

    #[test]
    fn tokens_stop_at_quoting_links_and_source_locations() {
        let line = row("see [spec](./docs/a.md:17), 'notes/b.md'");
        assert_eq!(token(&line, 14), Some(("./docs/a.md".to_owned(), 11..22)));
        assert_eq!(token(&line, 23), Some(("17".to_owned(), 23..25)));
        assert_eq!(token(&line, 33), Some(("notes/b.md".to_owned(), 29..39)));
        for delimiter in [3, 10, 22, 26] {
            assert_eq!(token(&line, delimiter), None, "{delimiter}");
        }
        assert_eq!(token(&line, 400), None);
    }

    #[test]
    fn a_full_stop_ending_a_sentence_is_left_out() {
        let line = row("edit src/main.rs. then ../ and ./. too");
        assert_eq!(token(&line, 6), Some(("src/main.rs".to_owned(), 5..16)));
        assert_eq!(token(&line, 16), None);
        assert_eq!(token(&line, 23), Some(("../".to_owned(), 23..26)));
        assert_eq!(token(&line, 31), Some(("./.".to_owned(), 31..34)));
        assert_eq!(token(&row(".."), 0), Some(("..".to_owned(), 0..2)));
    }

    #[test]
    fn file_names_with_a_lettered_extension_name_a_file_to_look_for() {
        let line =
            row("applied 2026_11_12_add.sql and updates/add.sql, ./add.sql in 3.6 s, see db/ API");
        let suffix = |column| {
            line.path_token_at(column)
                .and_then(|token| token.file_path_suffix())
                .map(|suffix| suffix.as_path().to_owned())
        };
        assert_eq!(suffix(8), Some("2026_11_12_add.sql".into()));
        assert_eq!(suffix(31), Some("updates/add.sql".into()));
        for column in [49, 61, 69, 74, 77] {
            assert_eq!(suffix(column), None, "{column}");
        }
    }

    #[test]
    fn wide_characters_cover_both_their_columns() {
        let cells = ["a", "/", "日", "", "本", "", ".", "m", "d", " ", "x"]
            .map(String::from)
            .to_vec();
        let line = TerminalRowCells::try_new(cells).unwrap();
        for column in [0, 3, 5, 8] {
            assert_eq!(
                token(&line, column),
                Some(("a/日本.md".to_owned(), 0..9)),
                "{column}"
            );
        }
        let after_a_wide_space = ["　", "", "b"].map(String::from).to_vec();
        assert_eq!(
            token(&TerminalRowCells::try_new(after_a_wide_space).unwrap(), 2),
            Some(("b".to_owned(), 2..3))
        );
    }

    #[test]
    fn rows_reject_oversized_and_control_cells() {
        assert!(TerminalRowCells::try_new(vec![" ".to_owned(); TERMINAL_ROW_CELLS_MAX]).is_ok());
        assert!(
            TerminalRowCells::try_new(vec![" ".to_owned(); TERMINAL_ROW_CELLS_MAX + 1]).is_err()
        );
        assert!(TerminalRowCells::try_new(vec!["\u{1b}".to_owned()]).is_err());
        assert!(TerminalRowCells::try_new(vec!["a".repeat(65)]).is_err());
    }
}
