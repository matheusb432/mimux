//! Ghostty color values: hex, X11 names, and the cell-relative keywords.

use mimux_models::{ghostty::config::TerminalColor, rgb_color::RgbColor};

/// X11's `rgb.txt` (MIT/X11 license) as Ghostty 1.3.1 embeds it: fixed columns for red,
/// green, and blue, then the name.
const X11_COLORS: &str = include_str!("x11_colors.txt");

/// Decodes `#rrggbb`, `rrggbb`, `#rgb`, `rgb`, or a case-insensitive X11 color name.
pub(super) fn decode_rgb(input: &str) -> Option<RgbColor> {
    let trimmed = input.trim_matches([' ', '\t']);
    x11_color(trimmed).or_else(|| hex_color(trimmed))
}

/// Decodes `cell-foreground`, `cell-background`, or an RGB color.
pub(super) fn decode_terminal_color(input: &str) -> Option<TerminalColor> {
    match input {
        "cell-foreground" => Some(TerminalColor::CellForeground),
        "cell-background" => Some(TerminalColor::CellBackground),
        _ => decode_rgb(input).map(TerminalColor::Rgb),
    }
}

fn hex_color(input: &str) -> Option<RgbColor> {
    let digits = input.strip_prefix('#').unwrap_or(input).as_bytes();
    let channel = |high: u8, low: u8| {
        let high = char::from(high).to_digit(16)?;
        let low = char::from(low).to_digit(16)?;
        u8::try_from(high * 16 + low).ok()
    };
    let [red, green, blue] = match *digits {
        [red, green, blue] => [
            channel(red, red)?,
            channel(green, green)?,
            channel(blue, blue)?,
        ],
        [
            red_high,
            red_low,
            green_high,
            green_low,
            blue_high,
            blue_low,
        ] => [
            channel(red_high, red_low)?,
            channel(green_high, green_low)?,
            channel(blue_high, blue_low)?,
        ],
        _ => return None,
    };
    Some(RgbColor::from_rgb(red, green, blue))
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
