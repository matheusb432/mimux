//! Terminal color palettes: full chrome + the 16-color ANSI ramp for each
//! colorful terminal theme, keyed by [`TerminalTheme`]. Pure static data —
//! `None` for `Default` (chrome from the shell's `:root` vars, ANSI left to
//! xterm). Values copied verbatim from the canonical iTerm2-Color-Schemes
//! Ghostty definitions. Host-tested.

use crate::terminal_settings::TerminalTheme;

/// A fully specified terminal color scheme: chrome plus the 16-color ANSI ramp
/// (`0..8` normal, `8..16` bright, xterm order). All values are `#rrggbb`.
pub struct AnsiPalette {
    pub background: &'static str,
    pub foreground: &'static str,
    pub cursor: &'static str,
    pub selection: &'static str,
    pub ansi: [&'static str; 16],
}

/// The palette for a colorful theme, or `None` for [`TerminalTheme::Default`]
/// (chrome derives from the shell; ANSI stays xterm's defaults).
pub fn colors_for(theme: TerminalTheme) -> Option<AnsiPalette> {
    let p = match theme {
        TerminalTheme::Default => return None,
        TerminalTheme::AyuMirage => AnsiPalette {
            background: "#1f2430",
            foreground: "#cccac2",
            cursor: "#ffcc66",
            selection: "#409fff",
            ansi: [
                "#171b24", "#ed8274", "#87d96c", "#facc6e", "#6dcbfa", "#dabafa", "#90e1c6",
                "#c7c7c7", "#686868", "#f28779", "#d5ff80", "#ffd173", "#73d0ff", "#dfbfff",
                "#95e6cb", "#ffffff",
            ],
        },
        TerminalTheme::AyuLight => AnsiPalette {
            background: "#f8f9fa",
            foreground: "#5c6166",
            cursor: "#ffaa33",
            selection: "#035bd6",
            ansi: [
                "#000000", "#ea6c6d", "#6cbf43", "#eca944", "#3199e1", "#9e75c7", "#46ba94",
                "#bababa", "#686868", "#f07171", "#86b300", "#f2ae49", "#399ee6", "#a37acc",
                "#4cbf99", "#d1d1d1",
            ],
        },
        TerminalTheme::CatppuccinMocha => AnsiPalette {
            background: "#1e1e2e",
            foreground: "#cdd6f4",
            cursor: "#f5e0dc",
            selection: "#f5e0dc",
            ansi: [
                "#45475a", "#f38ba8", "#a6e3a1", "#f9e2af", "#89b4fa", "#f5c2e7", "#94e2d5",
                "#bac2de", "#585b70", "#f7aec2", "#c2ecbf", "#fcd682", "#aeccfc", "#f398da",
                "#b1eae1", "#a6adc8",
            ],
        },
        TerminalTheme::GruvboxDark => AnsiPalette {
            background: "#282828",
            foreground: "#ebdbb2",
            cursor: "#ebdbb2",
            selection: "#665c54",
            ansi: [
                "#282828", "#cc241d", "#98971a", "#d79921", "#458588", "#b16286", "#689d6a",
                "#a89984", "#928374", "#fb4934", "#b8bb26", "#fabd2f", "#83a598", "#d3869b",
                "#8ec07c", "#ebdbb2",
            ],
        },
        TerminalTheme::TokyoNight => AnsiPalette {
            background: "#1a1b26",
            foreground: "#c0caf5",
            cursor: "#c0caf5",
            selection: "#33467c",
            ansi: [
                "#15161e", "#f7768e", "#9ece6a", "#e0af68", "#7aa2f7", "#bb9af7", "#7dcfff",
                "#a9b1d6", "#414868", "#f7768e", "#9ece6a", "#e0af68", "#7aa2f7", "#bb9af7",
                "#7dcfff", "#c0caf5",
            ],
        },
    };
    Some(p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal_settings::TerminalTheme;

    fn is_hex6(s: &str) -> bool {
        let b = s.as_bytes();
        b.len() == 7 && b[0] == b'#' && b[1..].iter().all(u8::is_ascii_hexdigit)
    }

    #[test]
    fn default_has_no_palette() {
        assert!(colors_for(TerminalTheme::Default).is_none());
    }

    #[test]
    fn every_colorful_theme_is_wellformed() {
        for theme in TerminalTheme::ALL {
            if theme == TerminalTheme::Default {
                continue;
            }
            let p = colors_for(theme).expect("colorful theme has a palette");
            assert!(is_hex6(p.background), "{}: bg", theme.id());
            assert!(is_hex6(p.foreground), "{}: fg", theme.id());
            assert!(is_hex6(p.cursor), "{}: cursor", theme.id());
            assert!(is_hex6(p.selection), "{}: selection", theme.id());
            assert_eq!(p.ansi.len(), 16);
            for (i, c) in p.ansi.iter().enumerate() {
                assert!(is_hex6(c), "{}: ansi[{i}]", theme.id());
            }
        }
    }

    #[test]
    fn ayu_mirage_matches_canonical() {
        let p = colors_for(TerminalTheme::AyuMirage).unwrap();
        assert_eq!(p.background, "#1f2430");
        assert_eq!(p.foreground, "#cccac2");
        assert_eq!(p.cursor, "#ffcc66");
        assert_eq!(p.ansi[0], "#171b24");
        assert_eq!(p.ansi[15], "#ffffff");
    }
}
