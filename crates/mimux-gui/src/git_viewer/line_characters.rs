//! The characters of a diff row's source line: which one a display column falls on, the columns
//! each covers, and the text a selection of them copies, cut at grapheme boundaries. A row holds
//! at most the line's first characters, so indices into it are indices into the whole line.

use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthChar;

/// Columns between the tab stops the diff draws lines with.
pub const TAB_STOP_COLUMNS: usize = 8;

/// Where a selection endpoint lies within a source line: on a character, by its index among the
/// line's Unicode scalar values, or past the line's last character.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum LinePoint {
    Character(usize),
    End,
}

/// The columns of `shown`'s characters, in order, a tab reaching the next tab stop.
fn character_columns_all(shown: &str) -> impl Iterator<Item = Range<usize>> + '_ {
    shown.chars().scan(0usize, |column, character| {
        let width = if character == '\t' {
            TAB_STOP_COLUMNS - *column % TAB_STOP_COLUMNS
        } else {
            character.width().unwrap_or(0)
        };
        let start = *column;
        *column += width;
        Some(start..*column)
    })
}

/// The character of `shown` drawn over display `column`, or `End` past its last.
#[must_use]
pub fn character_at_column(shown: &str, column: usize) -> LinePoint {
    character_columns_all(shown)
        .position(|columns| column < columns.end)
        .map_or(LinePoint::End, LinePoint::Character)
}

/// The display columns `point`'s character covers in `shown`; past its last character, the
/// empty range at its end.
#[must_use]
pub fn character_columns(shown: &str, point: LinePoint) -> Range<usize> {
    let width = display_width(shown);
    match point {
        LinePoint::Character(index) => character_columns_all(shown)
            .nth(index)
            .unwrap_or(width..width),
        LinePoint::End => width..width,
    }
}

/// The display columns `shown` takes.
#[must_use]
pub fn display_width(shown: &str) -> usize {
    character_columns_all(shown)
        .last()
        .map_or(0, |columns| columns.end)
}

/// The text of `line` from the grapheme holding `start` through the grapheme holding `end`,
/// empty when `start` lies past `end` or past the line's end.
#[must_use]
pub fn selected_characters(line: &str, start: LinePoint, end: LinePoint) -> &str {
    let byte_of = |point| match point {
        LinePoint::Character(index) => line
            .char_indices()
            .nth(index)
            .map_or(line.len(), |(byte, _)| byte),
        LinePoint::End => line.len(),
    };
    let start = byte_of(start);
    let end = byte_of(end);
    if start >= line.len() {
        return "";
    }
    let mut graphemes = line
        .grapheme_indices(true)
        .map(|(byte, grapheme)| byte..byte + grapheme.len());
    let first = graphemes
        .clone()
        .take_while(|grapheme| grapheme.start <= start)
        .last()
        .map_or(0, |grapheme| grapheme.start);
    let last = graphemes
        .find(|grapheme| end < grapheme.end)
        .map_or(line.len(), |grapheme| grapheme.end);
    if first < last { &line[first..last] } else { "" }
}

#[cfg(test)]
mod tests {
    use LinePoint::{Character, End};

    use super::*;

    #[test]
    fn columns_map_to_characters_through_tab_stops_and_wide_characters() {
        let shown = "a\tb界c";
        // a: 0, tab: 1..8, b: 8, 界: 9..11, c: 11.
        let expected = [
            (0, Character(0)),
            (1, Character(1)),
            (7, Character(1)),
            (8, Character(2)),
            (9, Character(3)),
            (10, Character(3)),
            (11, Character(4)),
            (12, End),
        ];
        for (column, point) in expected {
            assert_eq!(character_at_column(shown, column), point, "column {column}");
        }
        assert_eq!(character_columns(shown, Character(1)), 1..8);
        assert_eq!(character_columns(shown, Character(3)), 9..11);
        assert_eq!(character_columns(shown, Character(9)), 12..12);
        assert_eq!(character_columns(shown, End), 12..12);
        assert_eq!(display_width(shown), 12);
    }

    #[test]
    fn a_tab_reaches_the_next_stop_from_where_it_starts() {
        assert_eq!(character_columns("abcdefg\tx", Character(7)), 7..8);
        assert_eq!(character_columns("abcdefgh\tx", Character(8)), 8..16);
        assert_eq!(character_at_column("", 0), End);
    }

    #[test]
    fn combining_marks_take_no_column_of_their_own() {
        let shown = "e\u{301}x";
        assert_eq!(character_at_column(shown, 0), Character(0));
        assert_eq!(character_at_column(shown, 1), Character(2));
    }

    #[test]
    fn selects_characters_inclusively_and_through_the_line_end() {
        let line = "let total = 42;";
        assert_eq!(
            selected_characters(line, Character(4), Character(8)),
            "total"
        );
        assert_eq!(selected_characters(line, Character(12), End), "42;");
        assert_eq!(selected_characters(line, Character(0), Character(0)), "l");
        assert_eq!(selected_characters(line, Character(0), Character(99)), line);
    }

    #[test]
    fn selects_nothing_from_past_the_line_end_or_past_the_end_point() {
        assert_eq!(selected_characters("abc", End, End), "");
        assert_eq!(selected_characters("abc", Character(3), End), "");
        assert_eq!(selected_characters("abc", Character(2), Character(1)), "");
        assert_eq!(selected_characters("", Character(0), End), "");
    }

    #[test]
    fn cuts_whole_graphemes_around_the_selected_characters() {
        // "cafe" + combining acute, then a family emoji joined from three scalars.
        let line = "cafe\u{301} \u{1F468}\u{200D}\u{1F467}!";
        assert_eq!(
            selected_characters(line, Character(2), Character(3)),
            "fe\u{301}"
        );
        assert_eq!(
            selected_characters(line, Character(4), End),
            "e\u{301} \u{1F468}\u{200D}\u{1F467}!"
        );
        assert_eq!(
            selected_characters(line, Character(7), Character(8)),
            "\u{1F468}\u{200D}\u{1F467}"
        );
    }

    #[test]
    fn indices_count_scalars_not_bytes() {
        assert_eq!(
            selected_characters("ação ok", Character(1), Character(3)),
            "ção"
        );
    }
}
