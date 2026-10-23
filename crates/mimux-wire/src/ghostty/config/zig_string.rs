//! Zig string-literal escapes, which Ghostty uses for `text:` actions and quoted values.

/// Decodes `\n`, `\r`, `\t`, `\\`, `\'`, `\"`, `\xNN`, and `\u{N…}`. Like Ghostty, `\xNN`
/// yields the code point `U+00NN`, so the result is always UTF-8. Returns `None` for
/// malformed or unknown escapes.
pub(super) fn decode(text: &str) -> Option<String> {
    let mut decoded = String::with_capacity(text.len());
    let mut characters = text.chars();
    while let Some(character) = characters.next() {
        if character != '\\' {
            decoded.push(character);
            continue;
        }
        let escaped = match characters.next()? {
            'n' => '\n',
            'r' => '\r',
            't' => '\t',
            '\\' => '\\',
            '\'' => '\'',
            '"' => '"',
            'x' => {
                let high = characters.next()?.to_digit(16)?;
                let low = characters.next()?.to_digit(16)?;
                char::from_u32(high * 16 + low)?
            }
            'u' => decode_unicode_escape(&mut characters)?,
            _ => return None,
        };
        decoded.push(escaped);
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
            ("plain text", "plain text"),
            ("", ""),
            (r"\x1b[A", "\u{1b}[A"),
            (r"\x15", "\u{15}"),
            (r"\xff", "\u{ff}"),
            (r"a\nb\rc\td", "a\nb\rc\td"),
            (r#"\\ \' \""#, r#"\ ' ""#),
            (r"\u{1F600}!", "\u{1F600}!"),
            (r"\u{0}", "\0"),
            ("é→", "é→"),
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
