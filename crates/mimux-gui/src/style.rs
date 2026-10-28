//! The session window's stylesheet.

use gtk4::{gdk, prelude::*};
use mimux_models::{
    ghostty::config::{BackgroundOpacity, GhosttyConfig},
    rgb_color::RgbColor,
};

use crate::motion;

const STYLESHEET: &str = concat!(
    include_str!("style.css"),
    include_str!("quick_read_panel_widget.css"),
);
/// The style class that gives a GTK window its opaque background.
const WINDOW_BACKGROUND_CLASS: &str = "background";

/// The terminal's configured `background` at its `background-opacity`.
#[derive(Clone, Copy)]
pub(crate) struct TerminalBackground {
    color: RgbColor,
    opacity: BackgroundOpacity,
}

impl TerminalBackground {
    pub(crate) const fn from_config(config: &GhosttyConfig) -> Self {
        Self {
            color: config.background,
            opacity: config.background_opacity,
        }
    }

    pub(crate) fn is_opaque(self) -> bool {
        self.opacity >= BackgroundOpacity::OPAQUE
    }

    fn css(self) -> String {
        let [red, green, blue] = self.color.components();
        format!("rgba({red}, {green}, {blue}, {})", self.opacity.value())
    }
}

/// Adds the stylesheet to `display`; [`set_background`] changes its background later. The empty
/// page takes the terminal background, so the content area keeps its color whether a terminal or
/// the page shows.
///
/// The stylesheet outranks the user's `gtk.css`, where a full theme such as Sweet can land with
/// rules like `* { padding: 0; }` that would otherwise strip the window's own spacing.
pub(crate) fn load(display: &gdk::Display, background: TerminalBackground) -> gtk4::CssProvider {
    let provider = gtk4::CssProvider::new();
    set_background(&provider, background);
    gtk4::style_context_add_provider_for_display(
        display,
        &provider,
        gtk4::STYLE_PROVIDER_PRIORITY_USER + 1,
    );
    provider
}

/// Restyles the stylesheet `load` added for a reloaded `background`.
pub(crate) fn set_background(provider: &gtk4::CssProvider, background: TerminalBackground) {
    provider.load_from_string(&format!(
        "{STYLESHEET}\n{}\n.empty-page {{ background-color: {}; }}\n",
        motion::stylesheet(),
        background.css()
    ));
}

/// As Ghostty's windows do, a translucent terminal background drops the window's own.
pub(crate) fn show_window_background(
    window: &impl IsA<gtk4::Widget>,
    background: TerminalBackground,
) {
    if background.is_opaque() {
        window.add_css_class(WINDOW_BACKGROUND_CLASS);
    } else {
        window.remove_css_class(WINDOW_BACKGROUND_CLASS);
    }
}
