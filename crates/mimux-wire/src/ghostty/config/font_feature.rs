//! Ghostty's loose `font-feature` syntax, a variant of `HarfBuzz` feature strings.

use mimux_models::ghostty::config::{FontFeature, FontFeatureTag};

/// Decodes a comma-separated list such as `-calt, liga on, cv01=2`. Like Ghostty, a malformed
/// setting is skipped up to the next comma; each one is returned as an error with its text.
pub(super) fn decode_list(text: &str) -> Vec<Result<FontFeature, String>> {
    let mut cursor = Cursor {
        bytes: text.as_bytes(),
        position: 0,
    };
    let mut features = Vec::new();
    while cursor.position < cursor.bytes.len() {
        let start = cursor.position;
        let feature = decode_one(&mut cursor).ok_or_else(|| {
            String::from_utf8_lossy(&cursor.bytes[start..cursor.position])
                .trim_end_matches(',')
                .trim()
                .to_owned()
        });
        features.push(feature);
    }
    features
}

struct Cursor<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl Cursor<'_> {
    /// The end of input reads as the `,` boundary.
    fn next(&mut self) -> u8 {
        match self.bytes.get(self.position) {
            Some(byte) => {
                self.position += 1;
                *byte
            }
            None => b',',
        }
    }

    fn skip_past_boundary(&mut self) -> Option<FontFeature> {
        while self.position < self.bytes.len() {
            let byte = self.bytes[self.position];
            self.position += 1;
            if byte == b',' {
                break;
            }
        }
        None
    }
}

enum State {
    Space,
    Integer,
    Keyword,
    Done,
}

fn decode_one(cursor: &mut Cursor<'_>) -> Option<FontFeature> {
    let mut tag = Vec::with_capacity(4);
    let mut value: Option<u32> = None;
    loop {
        match cursor.next() {
            b' ' | b'\t' => continue,
            b',' => return None,
            b'+' => value = Some(1),
            b'-' => value = Some(0),
            b'"' | b'\'' => {}
            byte => tag.push(byte),
        }
        break;
    }
    while tag.len() < 4 {
        match cursor.next() {
            b',' => return None,
            b'"' | b'\'' => {}
            byte => tag.push(byte),
        }
    }
    let mut state = State::Space;
    loop {
        state = match state {
            State::Space => match cursor.next() {
                b' ' | b'\t' | b'"' | b'\'' => State::Space,
                b'=' if value.is_none() => State::Space,
                b',' => break,
                digit @ b'0'..=b'9' if value.is_none() => {
                    value = Some(u32::from(digit - b'0'));
                    State::Integer
                }
                b'o' | b'O' if value.is_none() => State::Keyword,
                _ => return cursor.skip_past_boundary(),
            },
            State::Integer => match cursor.next() {
                b',' => break,
                digit @ b'0'..=b'9' => {
                    let Some(next) = value?
                        .checked_mul(10)
                        .and_then(|value| value.checked_add(u32::from(digit - b'0')))
                    else {
                        return cursor.skip_past_boundary();
                    };
                    value = Some(next);
                    State::Integer
                }
                _ => return cursor.skip_past_boundary(),
            },
            State::Keyword => match (cursor.next(), value) {
                (b',', _) => return None,
                (b'n' | b'N', None) => {
                    value = Some(1);
                    State::Done
                }
                (b'f' | b'F', None) => {
                    value = Some(0);
                    State::Keyword
                }
                (b'f' | b'F', Some(_)) => State::Done,
                _ => return cursor.skip_past_boundary(),
            },
            State::Done => match cursor.next() {
                b' ' | b'\t' => State::Done,
                b',' => break,
                _ => return cursor.skip_past_boundary(),
            },
        };
    }
    let tag = FontFeatureTag::try_new(tag.try_into().ok()?).ok()?;
    Some(FontFeature {
        tag,
        value: value.unwrap_or(1),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Renders decoded settings as `tag=value`, keeping rejected text as errors.
    fn decoded(text: &str) -> Vec<Result<String, String>> {
        decode_list(text)
            .into_iter()
            .map(|feature| feature.map(|feature| format!("{}={}", feature.tag, feature.value)))
            .collect()
    }

    #[test]
    fn settings_follow_ghostty_enable_disable_and_value_forms() {
        for (text, expected) in [
            ("calt", "calt=1"),
            ("+calt", "calt=1"),
            ("-calt", "calt=0"),
            ("  calt on", "calt=1"),
            ("calt OFF", "calt=0"),
            ("calt=0", "calt=0"),
            ("cv01=2", "cv01=2"),
            ("cv01 = 3", "cv01=3"),
            ("cv01 4", "cv01=4"),
            ("\"liga\" 0", "liga=0"),
            ("'ss01'=1", "ss01=1"),
            ("calt on  ", "calt=1"),
        ] {
            assert_eq!(decoded(text), [Ok(expected.to_owned())], "{text}");
        }
    }

    #[test]
    fn lists_keep_valid_settings_and_name_malformed_ones() {
        assert_eq!(
            decoded("-calt, -liga, -dlig"),
            [
                Ok("calt=0".to_owned()),
                Ok("liga=0".to_owned()),
                Ok("dlig=0".to_owned())
            ]
        );
        assert_eq!(
            decoded("+calt=1, liga, cal, kern 99999999999, zero onn,dlig"),
            [
                Err("+calt=1".to_owned()),
                Ok("liga=1".to_owned()),
                Err("cal".to_owned()),
                Err("kern 99999999999".to_owned()),
                Err("zero onn".to_owned()),
                Ok("dlig=1".to_owned()),
            ]
        );
        assert_eq!(
            decoded(",calt"),
            [Err(String::new()), Ok("calt=1".to_owned())]
        );
        assert_eq!(decoded("calt 1 x"), [Err("calt 1 x".to_owned())]);
        assert_eq!(decoded("ca\u{e9}t"), [Err("caét".to_owned())]);
    }
}
