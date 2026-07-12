//! The terminal-renderer port: what the app needs from a terminal widget,
//! named for the capability — never the implementation. xterm.js is one adapter
//! (`render::xterm`); a future pure-Rust vt renderer (SSH-0030) is another.

pub mod palette;
pub mod xterm;

use crate::terminal_settings::TerminalFontSize;

/// Default scrollback (lines retained above the viewport).
pub const DEFAULT_SCROLLBACK: u32 = 5000;

/// Terminal chrome colors handed to xterm's `theme`, plus an optional 16-color
/// ANSI ramp for the colorful themes (`None` keeps xterm's well-tuned
/// defaults, since the 5 chrome tokens don't map cleanly to a full ANSI set).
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
    /// Read the 5 chrome colors from the resolved `:root` CSS variables, normalized
    /// to `rgb(...)` (xterm's parser does not accept Tailwind's `oklch()` values).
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

    /// Build a fully-colored terminal theme from a static [`palette::AnsiPalette`].
    /// `cursor_accent` mirrors the background (the glyph drawn under the cursor).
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

/// Resolve `var(name)` on :root to an `rgb(...)` string via a detached probe
/// element, so any color space (oklch, hex, named) is normalized to what xterm
/// accepts. Empty string if the DOM/window is unavailable.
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
    // Probe: set the value as a real color, read the browser-normalized rgb().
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

/// Everything the xterm adapter needs to construct a terminal.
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
    /// Readable Maple Mono defaults, themed from `theme`.
    pub fn new(theme: TermTheme, font_size: TerminalFontSize) -> Self {
        Self {
            font_family: "'Maple Mono','JetBrains Mono',monospace".to_string(),
            font_size: font_size.as_xterm_f32(),
            // Medium (500), not Regular (400): 400 reads too thin on the phone
            // terminal. The matching Maple Mono Medium face is embedded by
            // `just update` (xtask `update-fonts`) into `maple-mono.css`.
            font_weight: "500".to_string(),
            font_weight_bold: "700".to_string(),
            line_height: 1.2,
            letter_spacing: 0.0,
            scrollback: DEFAULT_SCROLLBACK,
            theme,
        }
    }
}

/// Composition seam: pick the concrete renderer. Swapping to a pure-Rust vt
/// renderer (SSH-0030) is a one-line change here plus a sibling adapter module.
pub fn make_renderer(cfg: &TerminalConfig) -> Box<dyn TerminalRenderer> {
    Box::new(xterm::XtermRenderer::new(cfg))
}

/// A mounted terminal surface: render PTY output, surface user input, report size.
pub trait TerminalRenderer {
    /// Attach to a DOM element and start rendering.
    fn mount(&self, node: &web_sys::Element);
    /// Move browser focus back to the terminal's input surface.
    fn focus(&self);
    /// Write PTY output bytes to the screen.
    fn write(&self, bytes: &[u8]);
    /// Register the keystroke callback (bytes the user typed → caller → WS).
    ///
    /// **One-shot setter — call at most once per renderer.** The underlying
    /// terminal widget (xterm.js `onData`) accumulates listeners; a second call
    /// would register a duplicate and leave the previous closure dangling.
    fn on_input(&self, cb: Box<dyn Fn(Vec<u8>) + 'static>);
    /// Fit to the container; return (cols, rows) after layout.
    fn fit(&self) -> (u16, u16);
    /// Scroll the viewport by whole pages; negative scrolls up (toward older
    /// scrollback). No-op inside an alt-screen TUI (no scrollback to move).
    fn scroll_pages(&self, delta: i32);
    /// Scroll the viewport by whole lines; negative scrolls up (older). Used
    /// for wheel ticks when mouse tracking is off.
    fn scroll_lines(&self, lines: i32);
    /// Whether the foreground program has enabled mouse tracking.
    fn mouse_tracking(&self) -> crate::input::mouse::MouseTracking;
    /// Current grid size `(cols, rows)` without re-fitting — for mapping a touch
    /// point to a cell.
    fn dims(&self) -> (u16, u16);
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
