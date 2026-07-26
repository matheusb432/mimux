//! Terminal renderer contract and xterm.js adapter selection.

pub mod palette;
pub mod xterm;

use crate::terminal_settings::TerminalFontSize;

/// Default number of retained scrollback lines.
pub const DEFAULT_SCROLLBACK: u32 = 5000;

/// Terminal chrome colors and an optional 16-color ANSI palette.
///
/// A missing ANSI palette preserves xterm's defaults.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TermTheme {
    pub background: String,
    pub foreground: String,
    pub cursor: String,
    pub cursor_accent: String,
    pub selection_background: String,
    pub ansi: Option<[String; 16]>,
}

impl TermTheme {
    /// Reads application colors from `:root` and normalizes them for xterm.
    pub fn from_root_vars() -> Self {
        Self {
            background: resolved_color("--bg"),
            foreground: resolved_color("--text"),
            cursor: resolved_color("--accent"),
            cursor_accent: resolved_color("--bg"),
            selection_background: resolved_color("--surface2"),
            ansi: None,
        }
    }

    /// Builds a complete terminal theme from a static ANSI palette.
    pub fn from_palette(p: &palette::AnsiPalette) -> Self {
        Self {
            background: p.background.to_string(),
            foreground: p.foreground.to_string(),
            cursor: p.cursor.to_string(),
            cursor_accent: p.background.to_string(),
            selection_background: p.selection.to_string(),
            ansi: Some(p.ansi.map(str::to_string)),
        }
    }
}

/// Resolves a root color variable through the browser's CSS parser.
///
/// Returns an empty string when the DOM is unavailable.
fn resolved_color(var: &str) -> String {
    use wasm_bindgen::JsCast;
    let Some(win) = web_sys::window() else {
        return String::new();
    };
    let Some(doc) = win.document() else {
        return String::new();
    };
    let Some(root) = doc.document_element() else {
        return String::new();
    };
    let raw = win
        .get_computed_style(&root)
        .ok()
        .flatten()
        .and_then(|s| s.get_property_value(var).ok())
        .unwrap_or_default();
    let raw = raw.trim();
    if raw.is_empty() {
        return String::new();
    }
    // A detached element lets the browser normalize any supported CSS color syntax.
    let Some(probe) = doc.create_element("span").ok() else {
        return raw.to_string();
    };
    let Ok(probe) = probe.dyn_into::<web_sys::HtmlElement>() else {
        return raw.to_string();
    };
    let _ = probe.style().set_property("color", raw);
    let _ = probe.style().set_property("display", "none");
    if let Some(body) = doc.body() {
        let _ = body.append_child(&probe);
    }
    let out = win
        .get_computed_style(&probe)
        .ok()
        .flatten()
        .and_then(|s| s.get_property_value("color").ok())
        .filter(|c| !c.is_empty())
        .unwrap_or_else(|| raw.to_string());
    probe.remove();
    out
}

/// Renderer construction settings.
#[derive(Clone, Debug, PartialEq)]
pub struct TerminalConfig {
    pub font_family: String,
    pub font_size: f32,
    pub font_weight: String,
    pub font_weight_bold: String,
    pub line_height: f32,
    pub letter_spacing: f32,
    pub scrollback: u32,
    pub theme: TermTheme,
}

impl TerminalConfig {
    /// Builds the phone-oriented Maple Mono defaults.
    pub fn new(theme: TermTheme, font_size: TerminalFontSize) -> Self {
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
pub fn make_renderer(cfg: &TerminalConfig) -> Box<dyn TerminalRenderer> {
    Box::new(xterm::XtermRenderer::new(cfg))
}

/// A mounted terminal surface for PTY output and user input.
pub trait TerminalRenderer {
    /// Attach to a DOM element and start rendering.
    fn mount(&self, node: &web_sys::Element);
    /// Move browser focus back to the terminal's input surface.
    fn focus(&self);
    /// Write PTY output bytes to the screen.
    fn write(&self, bytes: &[u8]);
    /// Registers the keystroke callback.
    ///
    /// Call this at most once per renderer because xterm accumulates listeners.
    fn on_input(&self, cb: Box<dyn Fn(Vec<u8>) + 'static>);
    /// Fits the container and returns `(columns, rows)`.
    fn fit(&self) -> (u16, u16);
    /// Scrolls by whole pages; negative values move toward older history.
    ///
    /// Alternate-screen programs have no local scrollback, so this is a no-op there.
    fn scroll_pages(&self, delta: i32);
    /// Scrolls local history by signed line count.
    fn scroll_lines(&self, lines: i32);
    /// Whether the foreground program has enabled mouse tracking.
    fn mouse_tracking(&self) -> crate::input::mouse::MouseTracking;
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
    use super::{TermTheme, TerminalConfig};
    use crate::terminal_settings::TerminalFontSize;

    fn probe_theme() -> TermTheme {
        TermTheme {
            background: "rgb(2, 6, 23)".into(),
            foreground: "rgb(241, 245, 249)".into(),
            cursor: "rgb(52, 211, 153)".into(),
            cursor_accent: "rgb(2, 6, 23)".into(),
            selection_background: "rgb(30, 41, 59)".into(),
            ansi: None,
        }
    }

    #[test]
    fn default_font_weight_is_medium_500() {
        let cfg = TerminalConfig::new(probe_theme(), TerminalFontSize::DEFAULT);
        assert_eq!(cfg.font_weight, "500");
    }

    #[test]
    fn from_root_vars_style_theme_has_no_ansi() {
        assert!(probe_theme().ansi.is_none());
    }

    #[test]
    fn from_palette_sets_ansi_and_mirrors_background_to_cursor_accent() {
        use crate::terminal_settings::TerminalTheme;
        let p = super::palette::colors_for(TerminalTheme::AyuMirage).unwrap();
        let t = TermTheme::from_palette(&p);
        assert_eq!(t.background, "#1f2430");
        assert_eq!(t.cursor_accent, "#1f2430");
        assert!(t.ansi.is_some());
        assert_eq!(t.ansi.unwrap()[0], "#171b24");
    }
}
