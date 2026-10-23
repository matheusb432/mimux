//! Splits Ghostty configuration text into `key = value` entries.

/// Ghostty reads each line into a 4096-byte buffer that also holds a `--` prefix.
const LINE_BYTES_MAX: usize = 4094;

#[derive(Debug, Eq, PartialEq)]
pub(super) struct ConfigEntry {
    /// One-based.
    pub(super) line: usize,
    pub(super) key: String,
    /// `None` when the line has no `=`.
    pub(super) value: Option<String>,
}

#[derive(Debug, Default, Eq, PartialEq)]
pub(super) struct DecodedLines {
    pub(super) entries: Vec<ConfigEntry>,
    /// One-based numbers of skipped lines longer than Ghostty reads.
    pub(super) overlong_lines: Vec<usize>,
}

/// Skips a byte order mark, blank lines, and `#` comments; trims blanks around keys and values
/// and strips one pair of double quotes surrounding a value.
pub(super) fn decode(text: &str) -> DecodedLines {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut decoded = DecodedLines::default();
    for (index, raw) in text.split('\n').enumerate() {
        let line = index + 1;
        if raw.len() > LINE_BYTES_MAX {
            decoded.overlong_lines.push(line);
            continue;
        }
        let entry = raw.trim_matches([' ', '\t', '\r']);
        if entry.is_empty() || entry.starts_with('#') {
            continue;
        }
        let (key, value) = match entry.split_once('=') {
            Some((key, value)) => (key, Some(unquote(value.trim_matches([' ', '\t'])))),
            None => (entry, None),
        };
        decoded.entries.push(ConfigEntry {
            line,
            key: key.trim_matches([' ', '\t']).to_owned(),
            value: value.map(str::to_owned),
        });
    }
    decoded
}

pub(super) fn unquote(value: &str) -> &str {
    value
        .strip_prefix('"')
        .and_then(|inner| inner.strip_suffix('"'))
        .unwrap_or(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(line: usize, key: &str, value: Option<&str>) -> ConfigEntry {
        ConfigEntry {
            line,
            key: key.to_owned(),
            value: value.map(str::to_owned),
        }
    }

    #[test]
    fn lines_follow_ghostty_trimming_comments_and_quotes() {
        let decoded = decode(
            "\u{feff}a\nb=42\r\n\n# comment\n  # indented comment\n  c  =  d e  \nf=  \"value \"\ng = \nh=\"\"\ni = \"unterminated\nj = x=y\n\t k\t=\t\"\"x\"\"",
        );
        assert_eq!(
            decoded.entries,
            [
                entry(1, "a", None),
                entry(2, "b", Some("42")),
                entry(6, "c", Some("d e")),
                entry(7, "f", Some("value ")),
                entry(8, "g", Some("")),
                entry(9, "h", Some("")),
                entry(10, "i", Some("\"unterminated")),
                entry(11, "j", Some("x=y")),
                entry(12, "k", Some("\"x\"")),
            ]
        );
        assert_eq!(decoded.overlong_lines, Vec::<usize>::new());
    }

    #[test]
    fn overlong_lines_are_skipped_without_losing_later_lines() {
        let longest = format!("font-family = {}", "a".repeat(LINE_BYTES_MAX - 14));
        let text = format!("{longest}\n{longest}a\nfont-size = 13");
        let decoded = decode(&text);
        assert_eq!(decoded.overlong_lines, [2]);
        assert_eq!(decoded.entries.len(), 2);
        assert_eq!(decoded.entries[1], entry(3, "font-size", Some("13")));
    }
}
