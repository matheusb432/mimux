//! Ghostty color values: hex, X11 color specifications and names, and the cell-relative keywords.

use mimux_models::{ghostty::config::TerminalColor, rgb_color::RgbColor};

/// X11's `rgb.txt` (MIT/X11 license) as Ghostty 1.4.0 embeds it: fixed columns for red,
/// green, and blue, then the name.
const X11_COLORS: &str = include_str!("x11_colors.txt");

/// Decodes a color as Ghostty 1.4.0's `RGB.parse` does, ignoring surrounding spaces and tabs:
/// `#` and 3, 6, 9, or 12 hex digits, a case-insensitive X11 color name, 3 or 6 hex digits
/// without `#`, `rgb:R/G/B` with one to four hex digits a channel, or `rgbi:R/G/B` with
/// intensities from 0 to 1.
pub(super) fn decode_rgb(input: &str) -> Option<RgbColor> {
    let trimmed = input.trim_matches([' ', '\t']);
    if let Some(digits) = trimmed.strip_prefix('#') {
        return hex_color(digits, &[3, 6, 9, 12]);
    }
    if let Some(color) = x11_color(trimmed) {
        return Some(color);
    }
    if let length @ (3 | 6) = trimmed.len() {
        return hex_color(trimmed, &[length]);
    }
    color_specification(trimmed)
}

/// Decodes `cell-foreground`, `cell-background`, or an RGB color.
pub(super) fn decode_terminal_color(input: &str) -> Option<TerminalColor> {
    match input {
        "cell-foreground" => Some(TerminalColor::CellForeground),
        "cell-background" => Some(TerminalColor::CellBackground),
        _ => decode_rgb(input).map(TerminalColor::Rgb),
    }
}

/// Three channels of equal width, when `digits` has one of the `lengths`.
fn hex_color(digits: &str, lengths: &[usize]) -> Option<RgbColor> {
    if !lengths.contains(&digits.len()) {
        return None;
    }
    let width = digits.len() / 3;
    let channel = |index: usize| hex_channel(digits.get(index * width..(index + 1) * width)?);
    Some(RgbColor::from_rgb(channel(0)?, channel(1)?, channel(2)?))
}

/// One to four hex digits scaled from their range to a byte's, rounding down.
fn hex_channel(digits: &str) -> Option<u8> {
    if digits.is_empty() || digits.len() > 4 || !digits.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return None;
    }
    let value = u32::from_str_radix(digits, 16).ok()?;
    let range = (1_u32 << (4 * digits.len())) - 1;
    u8::try_from(value * u32::from(u8::MAX) / range).ok()
}

/// X11's `rgb:R/G/B` and `rgbi:R/G/B` forms.
fn color_specification(text: &str) -> Option<RgbColor> {
    let channels = text.strip_prefix("rgb")?;
    let (channel, channels): (fn(&str) -> Option<u8>, &str) = match channels.strip_prefix('i') {
        Some(channels) => (intensity_channel, channels),
        None => (hex_channel, channels),
    };
    let (red, rest) = channels.strip_prefix(':')?.split_once('/')?;
    let (green, blue) = rest.split_once('/')?;
    Some(RgbColor::from_rgb(
        channel(red)?,
        channel(green)?,
        channel(blue)?,
    ))
}

/// A decimal from 0 to 1, with an optional sign and point and no exponent, scaled to a byte's
/// range and truncated, as Ghostty's `fraction.parse` and `RGB.fromIntensity` read it.
fn intensity_channel(text: &str) -> Option<u8> {
    let magnitude = text.strip_prefix(['+', '-']).unwrap_or(text);
    let (whole, fraction) = magnitude.split_once('.').unwrap_or((magnitude, ""));
    let digits_only = whole
        .bytes()
        .chain(fraction.bytes())
        .all(|byte| byte.is_ascii_digit());
    if whole.len() + fraction.len() == 0 || !digits_only {
        return None;
    }
    let magnitude: f64 = magnitude.parse().ok()?;
    let value = if text.starts_with('-') {
        -magnitude
    } else {
        magnitude
    };
    if !(0.0..=1.0).contains(&value) {
        return None;
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the value lies in 0 to 255, and Ghostty truncates it"
    )]
    Some((value * f64::from(u8::MAX)) as u8)
}

fn x11_color(name: &str) -> Option<RgbColor> {
    X11_COLORS.lines().find_map(|line| {
        let entry_name = line.get(12..)?.trim();
        if !entry_name.eq_ignore_ascii_case(name) {
            return None;
        }
        let channel = |range: std::ops::Range<usize>| line.get(range)?.trim().parse().ok();
        Some(RgbColor::from_rgb(
            channel(0..3)?,
            channel(4..7)?,
            channel(8..11)?,
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_decode_hex_and_x11_names_with_surrounding_blanks() {
        for (input, rgb) in [
            ("#0A0B0C", [10, 11, 12]),
            ("0a0b0c", [10, 11, 12]),
            ("#345", [0x33, 0x44, 0x55]),
            ("FFF", [255, 255, 255]),
            (" #AABBCC\t", [0xaa, 0xbb, 0xcc]),
            ("black", [0, 0, 0]),
            ("  ForestGreen ", [34, 139, 34]),
            ("medium spring green", [0, 250, 154]),
            ("snow", [255, 250, 250]),
            ("gray100", [255, 255, 255]),
        ] {
            let [red, green, blue] = rgb;
            assert_eq!(
                decode_rgb(input),
                Some(RgbColor::from_rgb(red, green, blue)),
                "{input}"
            );
        }
        for input in [
            "",
            "#",
            "#12345",
            "#1234567",
            "#ggg",
            "nosuchcolor",
            "##123",
            "123456789",
            "+ff",
            "#+fff",
        ] {
            assert_eq!(decode_rgb(input), None, "{input}");
        }
    }

    #[test]
    fn colors_decode_ghostty_1_4_wide_hex_and_x11_specifications() {
        for (input, rgb) in [
            ("#fffffffff", [255, 255, 255]),
            ("#ffffffffffff", [255, 255, 255]),
            ("#80000ffff", [127, 0, 255]),
            ("#800000000000", [127, 0, 0]),
            ("rgb:7f/a0a0/0", [127, 160, 0]),
            ("rgb:f/ff/fff", [255, 255, 255]),
            (" rgb:8/80/800 ", [136, 128, 127]),
            ("rgbi:1.0/0/0", [255, 0, 0]),
            ("rgbi:.5/0.25/-0", [127, 63, 0]),
            ("rgbi:+1/1./0.999", [255, 255, 254]),
        ] {
            let [red, green, blue] = rgb;
            assert_eq!(
                decode_rgb(input),
                Some(RgbColor::from_rgb(red, green, blue)),
                "{input}"
            );
        }
        for input in [
            "rgb:/0/0",
            "rgb:0/0",
            "rgb:0/0/0/0",
            "rgb:fffff/0/0",
            "rgb:+f/0/0",
            "RGB:f/f/f",
            "rgb;f/f/f",
            "rgbi:1.5/0/0",
            "rgbi:-0.5/0/0",
            "rgbi:1e0/0/0",
            "rgbi:./0/0",
            "rgbi:inf/0/0",
        ] {
            assert_eq!(decode_rgb(input), None, "{input}");
        }
    }

    #[test]
    fn terminal_colors_accept_cell_keywords_exactly() {
        assert_eq!(
            decode_terminal_color("cell-foreground"),
            Some(TerminalColor::CellForeground)
        );
        assert_eq!(
            decode_terminal_color("cell-background"),
            Some(TerminalColor::CellBackground)
        );
        assert_eq!(
            decode_terminal_color("#010203"),
            Some(TerminalColor::Rgb(RgbColor::from_rgb(1, 2, 3)))
        );
        assert_eq!(decode_terminal_color("Cell-Foreground"), None);
    }
}
