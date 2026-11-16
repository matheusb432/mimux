//! Zig string-literal escapes, which Ghostty uses for `text:` actions and quoted values.

/// Decodes `\n`, `\r`, `\t`, `\\`, `\'`, `\"`, `\xNN`, and `\u{N…}` into bytes, as Ghostty 1.4.0's
/// `config/string.zig` does: `\xNN` is the single byte `NN`, so the result is UTF-8 only when
/// those bytes form it, and the other escapes are code points written as UTF-8. Returns `None` for
/// malformed or unknown escapes.
pub(super) fn decode(text: &str) -> Option<Vec<u8>> {
    let mut decoded = Vec::with_capacity(text.len());
    let mut characters = text.chars();
    let mut utf8 = [0; 4];
    while let Some(character) = characters.next() {
        let character = if character == '\\' {
            match characters.next()? {
                'n' => '\n',
                'r' => '\r',
                't' => '\t',
                '\\' => '\\',
                '\'' => '\'',
                '"' => '"',
                'x' => {
                    let high = characters.next()?.to_digit(16)?;
                    let low = characters.next()?.to_digit(16)?;
                    decoded.push(u8::try_from(high * 16 + low).ok()?);
                    continue;
                }
                'u' => decode_unicode_escape(&mut characters)?,
                _ => return None,
            }
        } else {
            character
        };
        decoded.extend_from_slice(character.encode_utf8(&mut utf8).as_bytes());
    }
    Some(decoded)
}

fn decode_unicode_escape(characters: &mut std::str::Chars<'_>) -> Option<char> {
    if characters.next()? != '{' {
        return None;
    }
    let mut code_point: u32 = 0;
    let mut digits = 0;
    loop {
        let character = characters.next()?;
        if character == '}' {
            break;
        }
        code_point = code_point
            .checked_mul(16)?
            .checked_add(character.to_digit(16)?)?;
        digits += 1;
    }
    if digits == 0 {
        return None;
    }
    char::from_u32(code_point)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_decode_like_zig_string_literals() {
        for (text, decoded) in [
            ("plain text", b"plain text".as_slice()),
            ("", b""),
            (r"\x1b[A", b"\x1b[A"),
            (r"\x15", b"\x15"),
            (r"a\nb\rc\td", b"a\nb\rc\td"),
            (r#"\\ \' \""#, br#"\ ' ""#),
            (r"\u{1F600}!", "\u{1F600}!".as_bytes()),
            (r"\u{0}", b"\0"),
            (r"\u{ff}", "\u{ff}".as_bytes()),
            ("é→", "é→".as_bytes()),
        ] {
            assert_eq!(decode(text).as_deref(), Some(decoded), "{text}");
        }
    }

    #[test]
    fn byte_escapes_write_single_bytes_even_outside_utf8() {
        for (text, decoded) in [
            (r"\xff", b"\xff".as_slice()),
            (r"\xFF\x80", b"\xff\x80"),
            (r"\xe6\x97\xa5\xe6\x9c\xac", "日本".as_bytes()),
            (r"é\xe9", b"\xc3\xa9\xe9"),
        ] {
            assert_eq!(decode(text).as_deref(), Some(decoded), "{text}");
        }
    }

    #[test]
    fn malformed_escapes_are_rejected() {
        for text in [
            r"\",
            r"\q",
            r"\x1",
            r"\xg0",
            r"\u",
            r"\u{}",
            r"\u{110000}",
            r"\u{d800}",
            r"\u{41",
            r"\u41",
        ] {
            assert_eq!(decode(text), None, "{text}");
        }
    }
}
