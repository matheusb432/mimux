use unicode_linebreak::{BreakClass, break_property, linebreaks};
use unicode_segmentation::UnicodeSegmentation as _;
use unicode_width::UnicodeWidthStr as _;

#[derive(Clone, Copy)]
struct Cluster {
    byte: usize,
    columns: usize,
    space: bool,
    identifier_part: bool,
    break_before: bool,
}

#[derive(Default)]
pub(super) struct LineWrapper {
    clusters: Vec<Cluster>,
}

/// Byte offsets where screen rows after the first begin.
/// A row ends before a space that overflows it, else at its last line-break opportunity
/// whose word fits, else at its last identifier boundary, else after its indentation
/// when the next word fits, else at the grapheme that overflows it.
/// Splits `text` into rows of at most `width` columns, dropping the spaces that start a row.
pub(super) fn wrap_lines(text: &str, width: usize) -> Vec<String> {
    let mut starts = wrap_continuation_starts(text, width.max(1));
    starts.push(text.len());
    let mut start = 0;
    starts
        .into_iter()
        .map(|end| {
            let part = text[start..end].trim_start().to_owned();
            start = end;
            part
        })
        .collect()
}

pub(super) fn wrap_continuation_starts(text: &str, width: usize) -> Vec<usize> {
    LineWrapper::default().continuation_starts(text, width)
}

impl LineWrapper {
    pub fn continuation_starts(&mut self, text: &str, width: usize) -> Vec<usize> {
        // No grapheme occupies more columns than it has UTF-8 bytes.
        if text.len() <= width {
            return Vec::new();
        }
        self.clusters.clear();
        if text.bytes().all(|byte| matches!(byte, b' '..=b'~')) {
            self.clusters.extend(clusters(
                text,
                (0..text.len()).map(|byte| (byte, &text[byte..=byte])),
            ));
        } else {
            self.clusters.extend(clusters(text, grapheme_indices(text)));
        }
        let mut starts = Vec::new();
        let mut row = self.clusters.as_slice();
        while let Some(end) = row_end(row, width) {
            starts.push(row[end].byte);
            row = &row[end..];
        }
        starts
    }
}

fn grapheme_indices(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut remaining = text;
    let mut unicode = None;
    std::iter::from_fn(move || {
        let grapheme = match remaining.as_bytes() {
            // Adjacent printable ASCII characters cannot share a grapheme.
            [b' '..=b'~'] | [b' '..=b'~', b' '..=b'~', ..] => {
                unicode = None;
                &remaining[..1]
            }
            _ => unicode
                .get_or_insert_with(|| remaining.graphemes(true))
                .next()?,
        };
        let byte = text.len() - remaining.len();
        remaining = &remaining[grapheme.len()..];
        Some((byte, grapheme))
    })
}

fn row_end(row: &[Cluster], width: usize) -> Option<usize> {
    let mut columns = row.first()?.columns;
    let overflow = (1..row.len()).find(|&index| {
        columns += row[index].columns;
        columns > width
    })?;
    if row[overflow].space {
        return Some(overflow);
    }
    let moved_fits = |start: usize| columns_of(&row[start..=overflow]) <= width;
    let soft_break = (1..=overflow)
        .rev()
        .find(|&index| row[index].break_before)
        .filter(|&start| moved_fits(start) && word_fits(&row[start..], width));
    let content_start = row
        .iter()
        .position(|cluster| !cluster.space)
        .unwrap_or(overflow);
    let identifier_boundary = || {
        (content_start + 1..=overflow)
            .rev()
            .find(|&index| row[index].identifier_part != row[index - 1].identifier_part)
            .filter(|&start| moved_fits(start))
    };
    let row_end = soft_break
        .filter(|&start| start > content_start)
        .or_else(identifier_boundary)
        .or(soft_break)
        .unwrap_or(overflow);
    Some(row_end)
}

fn columns_of(clusters: &[Cluster]) -> usize {
    clusters.iter().map(|cluster| cluster.columns).sum()
}

fn word_fits(word: &[Cluster], width: usize) -> bool {
    let rest = word[1..]
        .iter()
        .take_while(|cluster| !cluster.space && !cluster.break_before);
    word[..1]
        .iter()
        .chain(rest)
        .try_fold(0, |columns, cluster| {
            Some(columns + cluster.columns).filter(|&columns| columns <= width)
        })
        .is_some()
}

fn clusters<'a>(
    text: &'a str,
    graphemes: impl Iterator<Item = (usize, &'a str)>,
) -> impl Iterator<Item = Cluster> {
    let mut opportunities = linebreaks(text).map(|(byte, _)| byte).peekable();
    graphemes.map(move |(byte, grapheme)| {
        while opportunities
            .next_if(|&opportunity| opportunity < byte)
            .is_some()
        {}
        Cluster {
            byte,
            columns: match grapheme.as_bytes() {
                [b' '..=b'~'] => 1,
                _ => grapheme.width(),
            },
            space: grapheme == " ",
            identifier_part: grapheme
                .chars()
                .next()
                .is_some_and(|character| character.is_alphanumeric() || character == '_'),
            break_before: opportunities.peek() == Some(&byte)
                && !follows_word_initial_hyphen(text, byte),
        }
    })
}

/// Unicode 15.1 rule `LB20a`, newer than the crate's tables, keeps `->` and `-flag` whole.
fn follows_word_initial_hyphen(text: &str, byte: usize) -> bool {
    let class = |character: char| break_property(u32::from(character));
    let mut before = text[..byte].chars().rev();
    matches!(before.next(), Some('-' | '\u{2010}'))
        && before.next().is_none_or(|previous| {
            matches!(
                class(previous),
                BreakClass::Mandatory
                    | BreakClass::CarriageReturn
                    | BreakClass::LineFeed
                    | BreakClass::NextLine
                    | BreakClass::Space
                    | BreakClass::ZeroWidthSpace
                    | BreakClass::Contingent
                    | BreakClass::NonBreakingGlue
            )
        })
        && text[byte..].chars().next().is_some_and(|next| {
            matches!(
                class(next),
                BreakClass::Alphabetic | BreakClass::HebrewLetter
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ascii_runs_preserve_unicode_grapheme_boundaries() {
        let samples = [
            "",
            "a",
            "two words",
            "\r\n",
            "e\u{301}",
            "\u{301}",
            "界",
            "👩‍💻",
            "👩🏽‍💻",
            "\u{200d}",
            "🇧🇷",
            "🇧🇷🇺🇸🇫",
            "\u{600}a",
            "क्\u{200d}ष",
            "\u{903}",
            "\u{1100}\u{1161}\u{11a8}",
            "♥\u{fe0f}",
            "1\u{fe0f}\u{20e3}",
            "\0",
            "\t",
        ];
        for (left, right) in samples
            .iter()
            .flat_map(|left| samples.iter().map(move |right| (left, right)))
        {
            for text in [format!("{left}{right}"), format!("ab{left} cd{right} ef")] {
                assert_eq!(
                    grapheme_indices(&text).collect::<Vec<_>>(),
                    text.grapheme_indices(true).collect::<Vec<_>>(),
                    "{text:?}"
                );
            }
        }
    }

    fn pieces(text: &str, width: usize) -> Vec<&str> {
        let starts = wrap_continuation_starts(text, width);
        let pieces = std::iter::once(0)
            .chain(starts.iter().copied())
            .zip(starts.iter().copied().chain(std::iter::once(text.len())))
            .map(|(start, end)| &text[start..end])
            .collect::<Vec<_>>();
        assert_eq!(pieces.concat(), text);
        for piece in &pieces {
            assert!(piece.width() <= width, "{piece:?} is wider than {width}");
        }
        pieces
    }

    #[test]
    fn rows_break_between_words() {
        assert_eq!(
            pieces("let item = ListItem::new(content);", 30),
            ["let item = ", "ListItem::new(content);"]
        );
        assert_eq!(
            pieces("render each ListItem in the list", 12),
            ["render each ", "ListItem in ", "the list"]
        );
        assert_eq!(
            pieces("path/to/a/nested/module.rs", 12),
            ["path/to/a/", "nested/", "module.rs"]
        );
        assert_eq!(pieces("fn f() -> Item", 8), ["fn f() ", "-> Item"]);
    }

    #[test]
    fn a_space_that_overflows_starts_the_next_row() {
        assert_eq!(pieces("alpha beta gamma", 10), ["alpha beta", " gamma"]);
    }

    #[test]
    fn words_wider_than_the_row_split_at_identifier_boundaries() {
        assert_eq!(
            pieces(
                "    List::new(rows).highlight_symbol(\"> \").block(Block::bordered().title(\"Entries\"))",
                40
            ),
            [
                "    List::new(rows).highlight_symbol",
                "(\"> \").block(Block::bordered().title(\"",
                "Entries\"))"
            ]
        );
    }

    #[test]
    fn identifiers_wider_than_the_row_split_by_grapheme() {
        assert_eq!(
            pieces("see configuration_value_with_suffix now", 10),
            ["see ", "configurat", "ion_value_", "with_suffi", "x now"]
        );
        assert_eq!(
            pieces("ab cde\u{301}fghij", 4),
            ["ab ", "cde\u{301}f", "ghij"]
        );
    }

    #[test]
    fn wide_graphemes_never_straddle_the_row_edge() {
        assert_eq!(pieces("ab 界界界", 5), ["ab 界", "界界"]);
        assert_eq!(pieces("ab 界界界", 4), ["ab ", "界界", "界"]);
        assert_eq!(pieces("x👩‍💻👩‍💻 end", 4), ["x👩‍💻", "👩‍💻 ", "end"]);
    }

    #[test]
    fn leading_indentation_stays_with_the_first_word_or_identifier_that_fits_after_it() {
        assert_eq!(
            pieces("        let value = compute();", 20),
            ["        let value = ", "compute();"]
        );
        assert_eq!(
            pieces("        configuration_value", 20),
            ["        ", "configuration_value"]
        );
        assert_eq!(
            pieces("    entries.iter().map(Item::new)", 30),
            ["    entries.iter().map(Item::", "new)"]
        );
        assert_eq!(
            pieces("    configuration_value_with_suffix", 12),
            ["    configur", "ation_value_", "with_suffix"]
        );
    }

    #[test]
    fn rows_that_fit_are_not_split() {
        assert_eq!(pieces("fn main() {}", 12), ["fn main() {}"]);
        assert_eq!(pieces("界界界", 6), ["界界界"]);
        assert_eq!(pieces("", 1), [""]);
    }
}
