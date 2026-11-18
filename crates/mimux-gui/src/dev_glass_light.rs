//! The development scenes' `--glass-light` presets, so an audition draws the glass light at each
//! strength beside the glass without it. The window's own tuning is [`GlassLight::WINDOW`].

use clap::ValueEnum;
use gtk4::gdk;

use crate::glass_light::{self, GlassLight};

/// The owner's GNOME button layout; the private GNOME Shell's default shows close alone.
const DECORATION_LAYOUT: &str = "appmenu:minimize,maximize,close";

/// Which light a scene draws on the glass.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, ValueEnum)]
pub(crate) enum GlassLightPreset {
    /// None: unlit glass and the GTK theme's buttons.
    Off,
    /// The window's own.
    #[default]
    Subtle,
    Balanced,
    Bold,
}

impl GlassLightPreset {
    const fn light(self) -> Option<GlassLight> {
        match self {
            Self::Off => None,
            Self::Subtle => Some(GlassLight::WINDOW),
            Self::Balanced => Some(GlassLight {
                hairline_alpha: 0.26,
                sheen_alpha: 0.08,
                sheen_height_px: 36,
                edge_alpha: 0.26,
                edge_glow_alpha: 0.09,
                edge_glow_width_px: 12,
                grain_alpha: 0.05,
                button_hover_fill_alpha: 0.1,
            }),
            Self::Bold => Some(GlassLight {
                hairline_alpha: 0.42,
                sheen_alpha: 0.14,
                sheen_height_px: 48,
                edge_alpha: 0.4,
                edge_glow_alpha: 0.16,
                edge_glow_width_px: 18,
                grain_alpha: 0.075,
                button_hover_fill_alpha: 0.12,
            }),
        }
    }
}

/// Lights `display`'s glass as `preset` says, and shows minimize, maximize, and close in its
/// header bars, as the owner's GNOME does.
pub(crate) fn load(display: &gdk::Display, preset: GlassLightPreset) {
    gtk4::Settings::for_display(display).set_gtk_decoration_layout(Some(DECORATION_LAYOUT));
    if let Some(light) = preset.light() {
        glass_light::load(display, light);
    }
}

/// [`load`]s `preset` on the default display, once GTK has one.
pub(crate) fn load_on_default_display(preset: GlassLightPreset) {
    if let Some(display) = gdk::Display::default() {
        load(&display, preset);
    }
}
