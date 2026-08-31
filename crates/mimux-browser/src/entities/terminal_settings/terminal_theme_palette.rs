//! Terminal chrome and ANSI palettes keyed by [`TerminalTheme`].
//!
//! One Dark Pro follows its upstream VS Code theme. The remaining palettes follow their
//! canonical iTerm2-Color-Schemes Ghostty definitions.

use super::terminal_settings_model::TerminalTheme;

/// Complete terminal chrome and 16-color ANSI palette in xterm order.
pub struct AnsiPalette {
    pub background: &'static str,
    pub foreground: &'static str,
    pub cursor: &'static str,
    pub selection: &'static str,
    pub ansi: [&'static str; 16],
}

/// Returns the complete palette for a terminal theme.
pub fn colors_for(theme: TerminalTheme) -> AnsiPalette {
    match theme {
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
        TerminalTheme::OneDarkPro => AnsiPalette {
            background: "#282c34",
            foreground: "#abb2bf",
            // The upstream theme leaves the terminal cursor unset, so use its editor cursor.
            cursor: "#528bff",
            // One Dark Pro uses #abb2bf30; this is its opaque blend over the background.
            selection: "#41454e",
            ansi: [
                "#3f4451", "#e05561", "#8cc265", "#d18f52", "#4aa5f0", "#c162de", "#42b3c2",
                "#d7dae0", "#4f5666", "#ff616e", "#a5e075", "#f0a45d", "#4dc4ff", "#de73ff",
                "#4cd1e0", "#e6e6e6",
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is_hex6(s: &str) -> bool {
        let b = s.as_bytes();
        b.len() == 7 && b[0] == b'#' && b[1..].iter().all(u8::is_ascii_hexdigit)
    }

    fn assert_wellformed(theme: TerminalTheme) {
        let palette = colors_for(theme);
        assert!(is_hex6(palette.background), "{}: bg", theme.id());
        assert!(is_hex6(palette.foreground), "{}: fg", theme.id());
        assert!(is_hex6(palette.cursor), "{}: cursor", theme.id());
        assert!(is_hex6(palette.selection), "{}: selection", theme.id());
        assert_eq!(palette.ansi.len(), 16);
        for (index, color) in palette.ansi.iter().enumerate() {
            assert!(is_hex6(color), "{}: ansi[{index}]", theme.id());
        }
    }

    #[test]
    fn every_theme_is_wellformed() {
        for theme in TerminalTheme::ALL {
            assert_wellformed(theme);
        }
    }

    #[test]
    fn ayu_mirage_matches_canonical() {
        let p = colors_for(TerminalTheme::AyuMirage);
        assert_eq!(p.background, "#1f2430");
        assert_eq!(p.foreground, "#cccac2");
        assert_eq!(p.cursor, "#ffcc66");
        assert_eq!(p.ansi[0], "#171b24");
        assert_eq!(p.ansi[15], "#ffffff");
    }

    #[test]
    fn one_dark_pro_matches_upstream_theme() {
        let p = colors_for(TerminalTheme::OneDarkPro);
        assert_eq!(p.background, "#282c34");
        assert_eq!(p.foreground, "#abb2bf");
        assert_eq!(p.cursor, "#528bff");
        assert_eq!(p.ansi[0], "#3f4451");
        assert_eq!(p.ansi[15], "#e6e6e6");
    }
}
