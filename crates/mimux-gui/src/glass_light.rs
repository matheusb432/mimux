//! The light on the glass family: the session window's top bar, the Agents sidebar, the overlay
//! panels, and the cards over the stage, the session palette and the task picker. One tuning,
//! [`GlassLight::WINDOW`], sets a hairline along the glass's top edge, a sheen fading down from
//! it, a lit edge where the glass meets the terminal, a still [frost grain](grain) inside the
//! glass, and the fill the header's flat buttons and window controls take under the pointer.
//!
//! The stylesheet [`load`] adds defines the tuning's values as CSS custom properties, which the
//! window's stylesheet draws the glass with, falling back to unlit glass where the light is not
//! loaded, and carries the header buttons' rules. The light lies over the glass's tint and under
//! its content, so it shows whether or not the terminal blurs a custom shader's picture beneath the
//! glass.

mod grain;

use gtk4::gdk;

/// The light's stylesheet outranks the window's own and the user's GTK theme, so a theme cannot
/// repaint the header's buttons.
const LIGHT_PRIORITY: u32 = gtk4::STYLE_PROVIDER_PRIORITY_USER + 2;
/// The header buttons' rules, which read the light's custom properties.
const HEADER_BUTTONS_CSS: &str = include_str!("glass_light.css");

/// One tuning of the light; each alpha is white's, from 0 to 1, unless it says otherwise.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct GlassLight {
    /// The hairline along the glass's top edge.
    pub(crate) hairline_alpha: f32,
    /// The sheen at the glass's top edge, which fades to nothing `sheen_height_px` below it.
    pub(crate) sheen_alpha: f32,
    pub(crate) sheen_height_px: u16,
    /// The line along the glass's edge toward the terminal.
    pub(crate) edge_alpha: f32,
    /// The glow along the inside of that edge, which fades to nothing `edge_glow_width_px` in.
    pub(crate) edge_glow_alpha: f32,
    pub(crate) edge_glow_width_px: u16,
    /// The frost grain's strongest specks, light and dark alike.
    pub(crate) grain_alpha: f32,
    /// A header button's fill under the pointer; pressing and turning it on deepen it.
    pub(crate) button_hover_fill_alpha: f32,
}

impl GlassLight {
    /// The light the windows draw.
    pub(crate) const WINDOW: Self = Self {
        hairline_alpha: 0.15,
        sheen_alpha: 0.045,
        sheen_height_px: 28,
        edge_alpha: 0.18,
        edge_glow_alpha: 0.045,
        edge_glow_width_px: 8,
        grain_alpha: 0.03,
        button_hover_fill_alpha: 0.08,
    };

    /// The custom properties the glass's rules read, with the grain's tile at `grain_url`.
    fn properties(self, grain_url: &str) -> String {
        let white = |alpha: f32| format!("rgba(255, 255, 255, {alpha})");
        format!(
            "window {{\n  \
             --glass-hairline: {};\n  \
             --glass-sheen: {};\n  \
             --glass-sheen-height: {}px;\n  \
             --glass-edge: {};\n  \
             --glass-edge-glow: {};\n  \
             --glass-edge-glow-width: {}px;\n  \
             --glass-button-hover-fill: {};\n  \
             --glass-grain: url(\"{grain_url}\");\n\
             }}\n",
            white(self.hairline_alpha),
            white(self.sheen_alpha),
            self.sheen_height_px,
            white(self.edge_alpha),
            white(self.edge_glow_alpha),
            self.edge_glow_width_px,
            white(self.button_hover_fill_alpha),
        )
    }

    fn stylesheet(self) -> String {
        format!(
            "{}{HEADER_BUTTONS_CSS}",
            self.properties(&grain::data_url(self.grain_alpha))
        )
    }
}

/// Adds the stylesheet that lights the glass with `light` to `display`.
pub(crate) fn load(display: &gdk::Display, light: GlassLight) -> gtk4::CssProvider {
    let provider = gtk4::CssProvider::new();
    provider.load_from_string(&light.stylesheet());
    gtk4::style_context_add_provider_for_display(display, &provider, LIGHT_PRIORITY);
    provider
}

#[cfg(test)]
mod tests;
