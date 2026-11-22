//! The light on the glass family: the session window's top bar, the Agents sidebar, the overlay
//! panels, and the cards over the stage, the session palette and the task picker. One tuning,
//! [`GlassLight::WINDOW`], sets a hairline along the glass's top edge, a sheen fading down from
//! it, a lit edge where the glass meets the terminal, a still [frost grain](grain) inside the
//! glass, and the fill the header's flat buttons and window controls take under the pointer.
//!
//! One template, `glass.css`, holds the glass rules' lit parts. The window's stylesheet carries
//! it [unlit](unlit_stylesheet), and the stylesheet [`load`] adds carries it lit with the tuning's
//! values, with the header buttons' rules. Both write every value concretely: GTK keeps a CSS
//! custom property's `var()` as tokens and parses them again each time it restyles a node, which
//! made each frame of a panel's motion parse the gradients and decode the grain's tile again. The
//! light lies over the glass's tint and under its content, so it shows whether or not the terminal
//! blurs a custom shader's picture beneath the glass.

mod grain;

use gtk4::gdk;

/// The light's stylesheet outranks the window's own and the user's GTK theme, so a theme cannot
/// repaint the header's buttons.
const LIGHT_PRIORITY: u32 = gtk4::STYLE_PROVIDER_PRIORITY_USER + 2;
/// The header buttons' rules, with a `{button_hover_fill}` placeholder.
const HEADER_BUTTONS_CSS: &str = include_str!("glass_light.css");
/// The glass rules' lit parts, with the placeholders [`GlassPaint::rules`] fills.
const GLASS_CSS: &str = include_str!("glass_light/glass.css");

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

    fn stylesheet(self) -> String {
        let paint = GlassPaint::lit(self, grain::data_url(self.grain_alpha));
        format!("{}{}", paint.rules(), self.header_buttons())
    }

    /// The header buttons' rules, with this light's fill under the pointer.
    fn header_buttons(self) -> String {
        HEADER_BUTTONS_CSS.replace("{button_hover_fill}", &white(self.button_hover_fill_alpha))
    }
}

/// The values the glass rules' lit parts take. Bars are the top bar and the Agents sidebar, cards
/// the palette, the overlay panels, and the shader strip; their unlit edges and hairlines differ.
/// Each alpha is white's.
#[derive(Clone, Debug, PartialEq)]
struct GlassPaint {
    bar_edge_alpha: f32,
    card_edge_alpha: f32,
    bar_hairline_alpha: f32,
    card_hairline_alpha: f32,
    sheen_alpha: f32,
    sheen_height_px: u16,
    edge_glow_alpha: f32,
    edge_glow_width_px: u16,
    /// The frost grain's tile as a `url()`'s address, or none for unlit glass.
    grain_url: Option<String>,
}

impl GlassPaint {
    /// Glass where the light is not loaded.
    const UNLIT: Self = Self {
        bar_edge_alpha: 0.12,
        card_edge_alpha: 0.14,
        bar_hairline_alpha: 0.0,
        card_hairline_alpha: 0.16,
        sheen_alpha: 0.0,
        sheen_height_px: 0,
        edge_glow_alpha: 0.0,
        edge_glow_width_px: 0,
        grain_url: None,
    };

    /// Glass under `light`, with the grain's tile at `grain_url`.
    fn lit(light: GlassLight, grain_url: String) -> Self {
        Self {
            bar_edge_alpha: light.edge_alpha,
            card_edge_alpha: light.edge_alpha,
            bar_hairline_alpha: light.hairline_alpha,
            card_hairline_alpha: light.hairline_alpha,
            sheen_alpha: light.sheen_alpha,
            sheen_height_px: light.sheen_height_px,
            edge_glow_alpha: light.edge_glow_alpha,
            edge_glow_width_px: light.edge_glow_width_px,
            grain_url: Some(grain_url),
        }
    }

    /// [`GLASS_CSS`] with each placeholder replaced by its value in CSS units.
    fn rules(&self) -> String {
        let grain = self.grain_url.as_ref().map_or_else(
            || "image(transparent)".to_owned(),
            |url| format!("url(\"{url}\")"),
        );
        let values = [
            ("{bar_edge}", white(self.bar_edge_alpha)),
            ("{card_edge}", white(self.card_edge_alpha)),
            ("{bar_hairline}", white(self.bar_hairline_alpha)),
            ("{card_hairline}", white(self.card_hairline_alpha)),
            ("{sheen}", white(self.sheen_alpha)),
            ("{sheen_height}", format!("{}px", self.sheen_height_px)),
            ("{edge_glow}", white(self.edge_glow_alpha)),
            (
                "{edge_glow_width}",
                format!("{}px", self.edge_glow_width_px),
            ),
            ("{grain}", grain),
        ];
        values
            .iter()
            .fold(GLASS_CSS.to_owned(), |rules, (placeholder, value)| {
                rules.replace(placeholder, value)
            })
    }
}

fn white(alpha: f32) -> String {
    format!("rgba(255, 255, 255, {alpha})")
}

/// The glass rules' unlit parts, which the window's stylesheet carries under the light's.
pub(crate) fn unlit_stylesheet() -> String {
    GlassPaint::UNLIT.rules()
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
