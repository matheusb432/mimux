//! Terminal renderer contract and xterm.js adapter selection.

use super::super::super::terminal_model::MouseTracking;
use crate::entities::terminal_settings::{AnsiPalette, TerminalFontSize};

/// Default number of retained scrollback lines.
pub const DEFAULT_SCROLLBACK: u32 = 5000;

/// Terminal chrome colors and 16-color ANSI palette.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalRendererTheme {
    pub background: String,
    pub foreground: String,
    pub cursor: String,
    pub cursor_accent: String,
    pub selection_background: String,
    pub ansi: [String; 16],
}

impl TerminalRendererTheme {
    /// Builds a complete terminal theme from a static ANSI palette.
    pub fn from_palette(p: &AnsiPalette) -> Self {
        Self {
            background: p.background.to_string(),
            foreground: p.foreground.to_string(),
            cursor: p.cursor.to_string(),
            cursor_accent: p.background.to_string(),
            selection_background: p.selection.to_string(),
            ansi: p.ansi.map(str::to_string),
        }
    }
}

/// Renderer construction settings.
#[derive(Clone, Debug, PartialEq)]
pub struct TerminalRendererConfig {
    pub font_family: String,
    pub font_size: f32,
    pub font_weight: String,
    pub font_weight_bold: String,
    pub line_height: f32,
    pub letter_spacing: f32,
    pub scrollback: u32,
    pub theme: TerminalRendererTheme,
}

impl TerminalRendererConfig {
    /// Builds the phone-oriented Maple Mono defaults.
    pub fn new(theme: TerminalRendererTheme, font_size: TerminalFontSize) -> Self {
        Self {
            font_family: "'Maple Mono','JetBrains Mono',monospace".to_string(),
            font_size: font_size.as_xterm_f32(),
            // Regular is too thin at phone terminal sizes; the embedded font includes Medium.
            font_weight: "500".to_string(),
            font_weight_bold: "700".to_string(),
            line_height: 1.2,
            letter_spacing: 0.0,
            scrollback: DEFAULT_SCROLLBACK,
            theme,
        }
    }
}

/// Creates the configured terminal renderer.
pub fn create_terminal_renderer(
    configuration: &TerminalRendererConfig,
) -> Box<dyn TerminalRenderer> {
    Box::new(super::xterm_renderer::XtermRenderer::new(configuration))
}

/// A mounted terminal surface for PTY output and user input.
pub trait TerminalRenderer {
    /// Attach to a DOM element and start rendering.
    fn mount(&self, node: &web_sys::Element);
    /// Move browser focus back to the terminal's input surface.
    fn focus(&self);
    /// Release browser focus before the terminal's input surface is hidden.
    fn blur(&self);
    /// Write PTY output bytes to the screen.
    fn write(&self, bytes: &js_sys::Uint8Array);
    /// Paste text through xterm's terminal-aware input path.
    fn paste(&self, text: &str);
    /// Registers the keystroke callback.
    ///
    /// Call this at most once per renderer because xterm accumulates listeners.
    fn on_input(&self, input_handler: Box<dyn Fn(Vec<u8>) + 'static>);
    /// Fits the container and returns `(columns, rows)`.
    fn fit(&self) -> (u16, u16);
    /// Scrolls local history by signed line count.
    fn scroll_lines(&self, lines: i32);
    /// Whether the foreground program has enabled mouse tracking.
    fn mouse_tracking(&self) -> MouseTracking;
    /// Returns the current `(columns, rows)` without re-fitting.
    fn dims(&self) -> (u16, u16);
    /// Selects a zero-based xterm buffer range.
    fn select(&self, column: u32, row: u32, length: u32);
    /// Returns the exact text in xterm's current selection.
    fn selection_text(&self) -> String;
    /// Clears xterm's current selection.
    fn clear_selection(&self);
    /// Returns the zero-based row at the top of the active viewport.
    fn viewport_y(&self) -> u32;
    /// Tear down the terminal and release resources.
    fn dispose(&self);
}

#[cfg(test)]
mod tests {
    use super::{TerminalRendererConfig, TerminalRendererTheme};
    use crate::entities::terminal_settings::TerminalFontSize;

    fn probe_theme() -> TerminalRendererTheme {
        TerminalRendererTheme {
            background: "rgb(2, 6, 23)".into(),
            foreground: "rgb(241, 245, 249)".into(),
            cursor: "rgb(52, 211, 153)".into(),
            cursor_accent: "rgb(2, 6, 23)".into(),
            selection_background: "rgb(30, 41, 59)".into(),
            ansi: std::array::from_fn(|_| "rgb(241, 245, 249)".into()),
        }
    }

    #[test]
    fn default_font_weight_is_medium_500() {
        let configuration = TerminalRendererConfig::new(probe_theme(), TerminalFontSize::DEFAULT);
        assert_eq!(configuration.font_weight, "500");
    }

    #[test]
    fn from_palette_sets_ansi_and_mirrors_background_to_cursor_accent() {
        use crate::entities::terminal_settings::{TerminalTheme, colors_for};
        let palette = colors_for(TerminalTheme::AyuMirage);
        let theme = TerminalRendererTheme::from_palette(&palette);
        assert_eq!(theme.background, "#1f2430");
        assert_eq!(theme.cursor_accent, "#1f2430");
        assert_eq!(theme.ansi[0], "#171b24");
    }
}
