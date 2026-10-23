//! Numbers in Zig's `std.fmt` syntax, which Ghostty uses for integer values.

/// The radix rule Ghostty passes to Zig's `parseInt`.
#[derive(Clone, Copy)]
pub(super) enum Radix {
    Decimal,
    /// Decimal unless prefixed by `0x`, `0o`, or `0b`.
    Prefixed,
}

/// Parses an optional `+` or `-` sign, digits in the radix, and `_` separators between digits.
pub(super) fn parse_integer<T: TryFrom<i128>>(text: &str, radix: Radix) -> Option<T> {
    let (negative, unsigned) = match text.as_bytes().first()? {
        b'+' => (false, &text[1..]),
        b'-' => (true, &text[1..]),
        _ => (false, text),
    };
    let (base, digits) = match radix {
        Radix::Decimal => (10, unsigned),
        Radix::Prefixed => split_prefix(unsigned),
    };
    if digits.is_empty() || digits.starts_with('_') || digits.ends_with('_') {
        return None;
    }
    let mut magnitude: i128 = 0;
    for character in digits.chars().filter(|character| *character != '_') {
        magnitude = magnitude
            .checked_mul(i128::from(base))?
            .checked_add(i128::from(character.to_digit(base)?))?;
    }
    T::try_from(if negative { -magnitude } else { magnitude }).ok()
}

fn split_prefix(text: &str) -> (u32, &str) {
    let prefix = text.get(..2).map(str::to_ascii_lowercase);
    match prefix.as_deref() {
        Some("0x") => (16, &text[2..]),
        Some("0o") => (8, &text[2..]),
        Some("0b") => (2, &text[2..]),
        _ => (10, text),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integers_follow_zig_signs_prefixes_and_separators() {
        for (text, radix, expected) in [
            ("42", Radix::Decimal, Some(42)),
            ("+42", Radix::Decimal, Some(42)),
            ("1_000", Radix::Decimal, Some(1000)),
            ("-0", Radix::Decimal, Some(0)),
            ("0x10", Radix::Decimal, None),
            ("0x10", Radix::Prefixed, Some(16)),
            ("0XfF", Radix::Prefixed, Some(255)),
            ("0o17", Radix::Prefixed, Some(15)),
            ("0b101", Radix::Prefixed, Some(5)),
            ("010", Radix::Prefixed, Some(10)),
            ("", Radix::Decimal, None),
            ("+", Radix::Decimal, None),
            ("_1", Radix::Decimal, None),
            ("1_", Radix::Decimal, None),
            ("0x", Radix::Prefixed, None),
            ("0x_1", Radix::Prefixed, None),
            ("1 ", Radix::Decimal, None),
            ("256", Radix::Decimal, Some(256)),
            ("-1", Radix::Decimal, None),
        ] {
            assert_eq!(parse_integer::<u16>(text, radix), expected, "{text}");
        }
        assert_eq!(parse_integer::<u8>("256", Radix::Decimal), None);
        assert_eq!(parse_integer::<i16>("-12", Radix::Decimal), Some(-12));
    }
}
