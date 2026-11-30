//! The viewer's colors and cell size, with which herdr-core answers its programs' queries: the
//! attachment asks the viewer's terminal for them, and takes the replies out of its input.

use serde::Serialize;

/// Asks the viewer's terminal for its foreground, background, and cursor colors and its cell
/// size in pixels, then for its primary device attributes, whose reply marks the end.
pub(super) const ASK_DISPLAY: &[u8] =
    b"\x1b]10;?\x1b\\\x1b]11;?\x1b\\\x1b]12;?\x1b\\\x1b[16t\x1b[c";

/// What the viewer's terminal looks like, as herdr-core's `Display` holds it; a fact its terminal
/// did not report is null, which keeps what herdr-core knew.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize)]
pub(super) struct DisplayFacts {
    /// `#rrggbb`.
    fg: Option<String>,
    bg: Option<String>,
    cursor: Option<String>,
    /// Width and height in pixels.
    cell: Option<[u32; 2]>,
}

impl DisplayFacts {
    pub(super) fn cell(&self) -> Option<[u32; 2]> {
        self.cell
    }

    /// Takes the replies to [`ASK_DISPLAY`] out of `input`, recording the facts they report, and
    /// the viewer's in-band size reports, which [the attachment](super::size_reports) sends
    /// instead, and returns the rest.
    ///
    /// herdr-core answers the same queries from its programs itself, so these replies only ever
    /// answer the attachment.
    pub(super) fn take_replies(&mut self, input: &[u8]) -> Vec<u8> {
        let mut rest = Vec::with_capacity(input.len());
        let mut index = 0;
        while index < input.len() {
            if let Some(length) = self.take_reply(&input[index..]) {
                index += length;
            } else {
                rest.push(input[index]);
                index += 1;
            }
        }
        rest
    }

    /// Records the reply `input` starts with and returns its length; none when it starts with
    /// neither a reply the attachment asks for nor a size report.
    fn take_reply(&mut self, input: &[u8]) -> Option<usize> {
        if let Some(body) = input.strip_prefix(b"\x1b]")
            && let [b'1', which @ (b'0' | b'1' | b'2'), b';', ..] = body
        {
            let (text_bytes, terminator_bytes) = osc_body(&body[3..])?;
            let color = rgb_color(&body[3..3 + text_bytes]);
            match which {
                b'0' => self.fg = color,
                b'1' => self.bg = color,
                _ => self.cursor = color,
            }
            return Some(2 + 3 + text_bytes + terminator_bytes);
        }
        let parameters = input.strip_prefix(b"\x1b[")?;
        let end = parameters
            .iter()
            .position(|byte| !(byte.is_ascii_digit() || matches!(byte, b';' | b'?')))?;
        match (&parameters[..end], parameters[end]) {
            ([b'6', b';', size @ ..], b't') => {
                let size = std::str::from_utf8(size).ok()?;
                let (height, width) = size.split_once(';')?;
                self.cell = Some([width.parse().ok()?, height.parse().ok()?]);
            }
            ([b'4', b'8', b';', size @ ..], b't')
                if size.split(|byte| *byte == b';').count() == 4 && !size.contains(&b'?') => {}
            ([b'?', attributes @ ..], b'c') if !attributes.contains(&b'?') => {}
            _ => return None,
        }
        Some(2 + end + 1)
    }
}

/// The length of an OSC's text and of its terminator, ST or BEL; none when it is unterminated.
fn osc_body(body: &[u8]) -> Option<(usize, usize)> {
    body.iter()
        .enumerate()
        .find_map(|(index, byte)| match byte {
            0x07 => Some((index, 1)),
            0x1b if body.get(index + 1) == Some(&b'\\') => Some((index, 2)),
            _ => None,
        })
}

/// `rgb:RRRR/GGGG/BBBB`, with any number of hex digits per channel, as `#rrggbb`.
fn rgb_color(text: &[u8]) -> Option<String> {
    let channels = std::str::from_utf8(text).ok()?.strip_prefix("rgb:")?;
    let mut color = String::from("#");
    let mut count = 0;
    for channel in channels.split('/') {
        let high_byte = channel.get(..2)?;
        u8::from_str_radix(high_byte, 16).ok()?;
        color.push_str(&high_byte.to_ascii_lowercase());
        count += 1;
    }
    (count == 3).then_some(color)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replies_leave_the_input_and_report_the_viewers_colors_and_cell_size() {
        let mut facts = DisplayFacts::default();

        let rest = facts.take_replies(
            b"a\x1b]11;rgb:ffff/8080/0000\x1b\\b\x1b]10;rgb:11/22/33\x07\x1b]12;rgb:AB/CD/EF\x1b\\\x1b[6;18;9t\x1b[?62;22cc",
        );

        assert_eq!(rest, b"abc");
        assert_eq!(
            facts,
            DisplayFacts {
                fg: Some("#112233".to_owned()),
                bg: Some("#ff8000".to_owned()),
                cursor: Some("#abcdef".to_owned()),
                cell: Some([9, 18]),
            }
        );
        assert_eq!(
            serde_json::to_value(&facts).unwrap(),
            serde_json::json!({"fg": "#112233", "bg": "#ff8000", "cursor": "#abcdef", "cell": [9, 18]})
        );
    }

    #[test]
    fn the_viewers_size_reports_leave_the_input() {
        let mut facts = DisplayFacts::default();

        assert_eq!(facts.take_replies(b"a\x1b[48;19;62;558;342tb"), b"ab");
        assert_eq!(facts, DisplayFacts::default());
    }

    #[test]
    fn keys_and_other_sequences_pass_through() {
        let mut facts = DisplayFacts::default();
        let input: &[u8] =
            b"\x1b[A\x1b[1;5C\x1b[>0;10;1c\x1b[8;19;62t\x1b[48;5u\x1b]11;rgb:ff/00/00\x1b[200~x";

        assert_eq!(facts.take_replies(input), input);
        assert_eq!(facts, DisplayFacts::default());
    }
}
