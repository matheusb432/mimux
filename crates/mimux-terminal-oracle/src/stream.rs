//! Invented terminal output that throughput benchmarks feed to Ghostty and to the engine.

use std::fmt::{self, Write as _};

/// What a throughput stream exercises; every line fits an 80-column screen and scrolls it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamKind {
    /// Printable ASCII words and punctuation without escapes.
    PlainAscii,
    /// Short runs that change 16-color, 256-color, and truecolor foregrounds and backgrounds,
    /// attributes, and underline styles and colors.
    SgrHeavy,
    /// Wide CJK text, emoji with presentation selectors, ZWJ sequences, skin tones, and flags,
    /// and box-drawing and block characters.
    WideEmoji,
}

impl StreamKind {
    pub const ALL: [Self; 3] = [Self::PlainAscii, Self::SgrHeavy, Self::WideEmoji];

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::PlainAscii => "plain-ascii",
            Self::SgrHeavy => "sgr-heavy",
            Self::WideEmoji => "wide-emoji",
        }
    }

    fn write_line(self, line: usize, stream: &mut String) -> fmt::Result {
        const WORDS: [&str; 12] = [
            "render", "frame", "cell", "glyph", "atlas", "shader", "cursor", "palette", "scroll",
            "damage", "grid", "row",
        ];
        let word = |offset: usize| WORDS[(line + offset) % WORDS.len()];
        let color = |factor: usize| (line * factor) % 256;
        match (self, line % 3) {
            (Self::PlainAscii, _) => write!(
                stream,
                "{line:>8} plain {} {} {} output ()[]{{}}<>;:,.!? {} {}",
                word(0),
                word(1),
                word(2),
                word(3),
                word(4)
            ),
            (Self::SgrHeavy, 0) => write!(
                stream,
                "\x1b[3{}m{}\x1b[0m \x1b[1;9{}m{}\x1b[0m \x1b[4{}m {} \x1b[0m \x1b[2;3mfaint italic\x1b[0m \x1b[7m{}\x1b[27m",
                line % 8,
                word(0),
                (line + 1) % 8,
                word(1),
                (line + 2) % 8,
                word(2),
                word(3)
            ),
            (Self::SgrHeavy, 1) => write!(
                stream,
                "\x1b[38;5;{}m{}\x1b[48;5;{}m {} \x1b[0m \x1b[4:3;58;5;{}mcurly\x1b[0m \x1b[4:2mdouble\x1b[24m \x1b[9;53m{}\x1b[0m",
                color(1),
                word(4),
                color(7),
                word(5),
                color(3),
                word(6)
            ),
            (Self::SgrHeavy, _) => write!(
                stream,
                "\x1b[38;2;{};{};{}mtruecolor {}\x1b[48;2;{};{};{}m background \x1b[0m \x1b[38:2::{}:{}:{}m{}\x1b[0m",
                color(1),
                color(3),
                color(5),
                word(7),
                color(11),
                color(13),
                color(17),
                color(19),
                color(23),
                color(29),
                word(8)
            ),
            (Self::WideEmoji, 0) => write!(
                stream,
                "{line:>8} 日本語のテキスト 中文字符 한국어 텍스트 ＡＢＣ {}",
                word(9)
            ),
            (Self::WideEmoji, 1) => write!(
                stream,
                "{line:>8} 😀 🎉 🚀 🦀 ☺\u{FE0F} ❤\u{FE0F} 👨\u{200D}👩\u{200D}👧 👍🏽 🇧🇷 🇯🇵 1\u{FE0F}\u{20E3} {}",
                word(10)
            ),
            (Self::WideEmoji, _) => write!(
                stream,
                "{line:>8} ├── {} ─ │ ░▒▓█ ┌─┬─┐ ╭─╮ ⣿⡇ e\u{301} {}",
                word(11),
                word(0)
            ),
        }
    }
}

/// Builds at least `bytes_min` bytes of `kind` output in whole lines; the same arguments
/// always yield the same bytes.
#[must_use]
pub fn throughput_stream(kind: StreamKind, bytes_min: usize) -> Vec<u8> {
    let mut stream = String::with_capacity(bytes_min + 256);
    let mut line = 0;
    while stream.len() < bytes_min {
        // Writing to a String cannot fail.
        let _ = kind.write_line(line, &mut stream);
        stream.push_str("\r\n");
        line += 1;
    }
    stream.into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streams_end_on_whole_lines_and_repeat_exactly() {
        for kind in StreamKind::ALL {
            let stream = throughput_stream(kind, 4096);
            assert!(stream.len() >= 4096, "{}", kind.name());
            assert!(stream.ends_with(b"\r\n"), "{}", kind.name());
            assert_eq!(stream, throughput_stream(kind, 4096), "{}", kind.name());
        }
    }
}
