//! Terminal renderer contract and xterm.js adapter selection.

use super::super::super::terminal_model::{
    terminal_input::TerminalInput, terminal_pointer_input::MouseTracking,
};
use crate::views::terminal::terminal_settings::{
    terminal_settings_model::TerminalFontSize, terminal_theme_palette::AnsiPalette,
};

/// Default number of retained scrollback lines.
pub const DEFAULT_SCROLLBACK: u32 = 5000;
const SMOOTH_SCROLL_DURATION_MILLISECONDS: u16 = 0;
const TERMINAL_FONT_FAMILY: &str = "Maple Mono";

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
    pub smooth_scroll_duration_milliseconds: u16,
    pub theme: TerminalRendererTheme,
}

impl TerminalRendererConfig {
    /// Builds the phone-oriented Maple Mono defaults.
    pub fn new(theme: TerminalRendererTheme, font_size: TerminalFontSize) -> Self {
        Self {
            font_family: format!("'{TERMINAL_FONT_FAMILY}',ui-monospace,monospace"),
            font_size: font_size.as_xterm_f32(),
            // Regular is too thin at phone terminal sizes; the embedded font includes Medium.
            font_weight: "500".to_string(),
            font_weight_bold: "700".to_string(),
            line_height: 1.2,
            letter_spacing: 0.0,
            scrollback: DEFAULT_SCROLLBACK,
            smooth_scroll_duration_milliseconds: SMOOTH_SCROLL_DURATION_MILLISECONDS,
            theme,
        }
    }

    pub(in crate::views::terminal) fn font_face_load_descriptors(&self) -> [String; 2] {
        [
            format!("{} 1em '{TERMINAL_FONT_FAMILY}'", self.font_weight),
            format!("{} 1em '{TERMINAL_FONT_FAMILY}'", self.font_weight_bold),
        ]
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
    /// Discards the previous stream, preserving the negotiated dimensions and input binding.
    fn start_fresh_stream(&self);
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
    fn on_input(&self, input_handler: Box<dyn Fn(TerminalInput) + 'static>);
    /// Registers the callback for applied dimension changes, once per renderer.
    fn on_resize(&self, handler: std::rc::Rc<dyn Fn(u16, u16)>);
    /// Coalesces layout requests until queued output has been parsed, then fits and repaints.
    fn fit(&self);
    /// Repaints the negotiated grid without resizing, scrolling, or taking input focus.
    fn refresh(&self);
    /// Keeps the negotiated size stable while a replacement stream is opening.
    fn cancel_pending_fit(&self);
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
    use crate::views::terminal::terminal_settings::terminal_settings_model::TerminalFontSize;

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
    fn default_font_is_embedded_maple_mono_medium_500() {
        let configuration = TerminalRendererConfig::new(probe_theme(), TerminalFontSize::DEFAULT);
        assert_eq!(
            configuration.font_family,
            "'Maple Mono',ui-monospace,monospace"
        );
        assert_eq!(configuration.font_weight, "500");
        assert_eq!(configuration.font_weight_bold, "700");
        assert_eq!(
            configuration.font_face_load_descriptors(),
            ["500 1em 'Maple Mono'", "700 1em 'Maple Mono'"]
        );
    }

    #[test]
    fn scrolling_is_immediate_when_animation_frames_are_throttled() {
        let configuration = TerminalRendererConfig::new(probe_theme(), TerminalFontSize::DEFAULT);

        assert_eq!(configuration.smooth_scroll_duration_milliseconds, 0);
    }

    #[test]
    fn from_palette_sets_ansi_and_mirrors_background_to_cursor_accent() {
        use crate::views::terminal::terminal_settings::{
            terminal_settings_model::TerminalTheme, terminal_theme_palette::colors_for,
        };
        let palette = colors_for(TerminalTheme::AyuMirage);
        let theme = TerminalRendererTheme::from_palette(&palette);
        assert_eq!(theme.background, "#1f2430");
        assert_eq!(theme.cursor_accent, "#1f2430");
        assert_eq!(theme.ansi[0], "#171b24");
    }
}
