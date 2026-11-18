//! The text representation shared by terminal display and server-side search.

use unicode_segmentation::UnicodeSegmentation as _;
use unicode_width::UnicodeWidthStr as _;

#[must_use]
pub fn printable(text: &str) -> String {
    if !text.chars().any(char::is_control) {
        return text.to_owned();
    }
    let mut result = String::with_capacity(text.len());
    let mut column = 0;
    for grapheme in text.graphemes(true) {
        append_grapheme(&mut result, &mut column, grapheme);
    }
    result
}

/// Appends one grapheme using the terminal's four-column tabs and visible control escapes.
pub fn append_grapheme(result: &mut String, column: &mut usize, grapheme: &str) {
    if grapheme == "\t" {
        let spaces = 4 - *column % 4;
        result.extend(std::iter::repeat_n(' ', spaces));
        *column += spaces;
    } else if grapheme.chars().any(char::is_control) {
        for character in grapheme.chars() {
            let escaped = character.escape_default();
            *column += escaped.len();
            result.extend(escaped);
        }
    } else {
        result.push_str(grapheme);
        *column += grapheme.width();
    }
}
