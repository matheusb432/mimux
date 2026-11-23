//! One tuning of the Agents column's glass, after the MUX-0343 glass decisions: how the terminal
//! filters the custom shader picture beneath the column, and the tint GTK draws over it. The
//! window draws [`GlassLook::SMOKED`] beneath the column and its top bar, and beneath the cards
//! over the stage, whose scrim dims the picture again, [`GlassLook::SMOKED_BEHIND_SCRIM`]; the
//! development scenes take others, so tunings can be compared side by side. [The glass
//! light](crate::glass_light) lights the glass over its tint.

use gtk4::{gdk, graphene, prelude::*};
use mimux_terminal_renderer::opengl::{GlassFilter, GlassPane, GlassRect, GlassStrip};

use crate::{
    overlay_layer::{LayerRect, OverlayLayer, PANEL_CORNER_RADIUS_PX, PanelBackdrop},
    stage_card_glass::{CARD_CORNER_RADIUS_PX, CardBackdrop, StageCardGlass},
    surface_layout::{FramebufferScale, StartColumn, SurfacePixels},
    top_bar::TOP_BAR_CSS_CLASS,
};

/// How much of the picture the stage cards' scrim keeps, as `.palette-scrim.dimming` in the
/// stylesheet sets it.
const CARD_SCRIM_KEPT: f32 = 0.5;

/// The tint's stylesheet outranks the window's own, which leaves the panel without a background.
const TINT_PRIORITY: u32 = gtk4::STYLE_PROVIDER_PRIORITY_USER + 2;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct GlassLook {
    /// The blur's standard deviation in logical pixels, as CSS `blur()` takes it.
    pub(crate) blur_radius: f32,
    /// Kawase passes that reach the radius; more smooth a wide one better.
    pub(crate) blur_passes: u8,
    /// Scales the blurred colors' saturation, as CSS `saturate()` does.
    pub(crate) saturation: f32,
    /// Scales the blurred colors, as CSS `brightness()` does.
    pub(crate) brightness: f32,
    /// Drawn over the filtered picture.
    pub(crate) tint: gdk::RGBA,
}

impl GlassLook {
    /// Dark smoked glass, which the window draws: a wide blur under a heavy tint leaves the
    /// picture only a glow behind the rows.
    pub(crate) const SMOKED: Self = Self {
        blur_radius: 44.0,
        blur_passes: 8,
        saturation: 1.1,
        brightness: 0.35,
        tint: gdk::RGBA::new(8.0 / 255.0, 6.0 / 255.0, 16.0 / 255.0, 0.62),
    };

    /// [`Self::SMOKED`] beneath a card whose scrim dims the picture too: brighter by what the
    /// scrim takes, so the glow through the card matches the panels'.
    pub(crate) const SMOKED_BEHIND_SCRIM: Self = Self {
        brightness: Self::SMOKED.brightness / CARD_SCRIM_KEPT,
        ..Self::SMOKED
    };

    /// The terminal's filter on a framebuffer at `scale`.
    fn filter(self, scale: FramebufferScale) -> GlassFilter {
        #[expect(
            clippy::cast_possible_truncation,
            reason = "surface scales are small numbers"
        )]
        let scale = scale.factor() as f32;
        GlassFilter::new(
            self.blur_radius * scale,
            self.blur_passes,
            self.saturation,
            self.brightness,
        )
    }

    /// The rule that tints the Agents panel and the top bar.
    fn tint_css(self) -> String {
        format!(
            ".agents-panel, .{TOP_BAR_CSS_CLASS} {{ background-color: {}; }}\n",
            self.tint
        )
    }
}

/// Adds the stylesheet that tints the Agents panel and the top bar with `look` to `display`.
pub(crate) fn load_tint(display: &gdk::Display, look: GlassLook) -> gtk4::CssProvider {
    let provider = gtk4::CssProvider::new();
    provider.load_from_string(&look.tint_css());
    gtk4::style_context_add_provider_for_display(display, &provider, TINT_PRIORITY);
    provider
}

/// The glass beneath a column over the terminal's start edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ColumnGlass {
    pub(crate) column: StartColumn,
    pub(crate) look: GlassLook,
    /// How much of the blurred picture shows, from 0 to 1, as the glass fades in and out.
    pub(crate) strength: f32,
}

impl ColumnGlass {
    /// The strip the renderer blurs on a surface of `pixels`: the column's width there.
    pub(crate) fn strip(self, pixels: SurfacePixels) -> GlassStrip {
        let width = self
            .column
            .width_beside(pixels.scale.logical_floor(pixels.width));
        GlassStrip::new(
            pixels.physical_edge_x(f64::from(width)),
            self.look.filter(pixels.scale),
            self.strength,
        )
    }
}

/// A band over the terminal's top edge, as the session window's top bar lies over it: the
/// terminal's grid keeps below it, and the picture beneath it blurs as glass.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct BandGlass {
    /// The band's height in the terminal's logical pixels.
    pub(crate) height: u32,
    pub(crate) look: GlassLook,
}

impl BandGlass {
    /// The rows the band covers on a surface of `pixels`.
    pub(crate) fn inset(self, pixels: SurfacePixels) -> u32 {
        pixels.physical_edge_y(f64::from(self.height))
    }

    /// The pane the renderer blurs on a surface of `pixels`: the band across its whole width.
    pub(crate) fn pane(self, pixels: SurfacePixels) -> GlassPane {
        GlassPane::new(
            GlassRect {
                x: 0,
                y: 0,
                width: pixels.width,
                height: self.inset(pixels),
            },
            0,
            self.look.filter(pixels.scale),
            1.0,
        )
    }
}

/// The glass beneath a panel on the window's overlay layer, which lies over the terminal.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PanelGlass {
    /// The panel, in the terminal's logical pixels.
    pub(crate) rect: LayerRect,
    pub(crate) corner_radius: f32,
    pub(crate) look: GlassLook,
    /// How much of the blurred picture shows, from 0 to 1, as the glass fades in and out.
    pub(crate) strength: f32,
}

impl PanelGlass {
    /// The pane the renderer blurs on a surface of `pixels`, in its physical pixels.
    pub(crate) fn pane(self, pixels: SurfacePixels) -> GlassPane {
        let rect = self.rect;
        let (left, right) = (
            pixels.physical_edge_x(f64::from(rect.x)),
            pixels.physical_edge_x(f64::from(rect.x + rect.width)),
        );
        let (top, bottom) = (
            pixels.physical_edge_y(f64::from(rect.y)),
            pixels.physical_edge_y(f64::from(rect.y + rect.height)),
        );
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a panel's corner radius is a few pixels and not negative"
        )]
        let corner_radius = pixels
            .scale
            .physical_f64(f64::from(self.corner_radius))
            .round()
            .max(0.0) as u32;
        GlassPane::new(
            GlassRect {
                x: left,
                y: top,
                width: right.saturating_sub(left),
                height: bottom.saturating_sub(top),
            },
            corner_radius,
            self.look.filter(pixels.scale),
            self.strength,
        )
    }
}

/// The glass beneath `backdrop`, a panel on `layer`, in `terminal`'s coordinates, while only the
/// terminal lies beneath the panel.
pub(crate) fn panel_glass(
    layer: &OverlayLayer,
    terminal: &impl IsA<gtk4::Widget>,
    backdrop: PanelBackdrop,
) -> Option<PanelGlass> {
    if !layer.lies_beneath(backdrop.rect, terminal) {
        return None;
    }
    let rect = rect_within(layer.widget(), terminal, backdrop.rect)?;
    Some(PanelGlass {
        rect,
        corner_radius: PANEL_CORNER_RADIUS_PX,
        look: GlassLook::SMOKED,
        strength: backdrop.strength,
    })
}

/// The glass beneath `backdrop`, the card `glass` follows, in `terminal`'s coordinates, while only
/// the terminal lies beneath the card.
pub(crate) fn card_glass(
    glass: &StageCardGlass,
    terminal: &impl IsA<gtk4::Widget>,
    backdrop: CardBackdrop,
) -> Option<PanelGlass> {
    if !glass.lies_beneath(backdrop.rect, terminal) {
        return None;
    }
    let rect = rect_within(&glass.stage()?, terminal, backdrop.rect)?;
    Some(PanelGlass {
        rect,
        corner_radius: CARD_CORNER_RADIUS_PX,
        look: GlassLook::SMOKED_BEHIND_SCRIM,
        strength: backdrop.strength,
    })
}

/// `rect`, in `from`'s coordinates, in `to`'s.
fn rect_within(
    from: &impl IsA<gtk4::Widget>,
    to: &impl IsA<gtk4::Widget>,
    rect: LayerRect,
) -> Option<LayerRect> {
    let origin = from.compute_point(to, &graphene::Point::new(rect.x, rect.y))?;
    Some(LayerRect {
        x: origin.x(),
        y: origin.y(),
        ..rect
    })
}

/// Where to look for what lies beneath glass over `rect`, whose corners `corner_radius` rounds:
/// its corners, inset by the rounding, its edges' middles, and its middle.
pub(crate) fn beneath_samples(rect: LayerRect, corner_radius: f32) -> [graphene::Point; 9] {
    let inset = corner_radius.min(rect.width / 2.0).min(rect.height / 2.0);
    let columns = [
        rect.x + inset,
        rect.x + rect.width / 2.0,
        rect.x + rect.width - inset,
    ];
    let rows = [
        rect.y + inset,
        rect.y + rect.height / 2.0,
        rect.y + rect.height - inset,
    ];
    std::array::from_fn(|index| graphene::Point::new(columns[index % 3], rows[index / 3]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_strip_spans_the_column_in_physical_pixels_and_blurs_by_the_scaled_radius() {
        let glass = ColumnGlass {
            column: StartColumn {
                width: 400,
                width_min: 200,
                surface_width_min: 320,
            },
            look: GlassLook::SMOKED,
            strength: 0.5,
        };
        let pixels = |width, scale| {
            SurfacePixels::aligned(
                width,
                1200,
                FramebufferScale::from_surface_scale(scale).unwrap(),
            )
            .unwrap()
        };
        let wide = glass.strip(pixels(2400, 2.0));
        assert_eq!(wide.width(), 800);
        assert_eq!(wide.filter().blur_radius(), 88.0);
        assert_eq!(wide.strength(), 0.5);
        // A 600-pixel surface leaves the terminal its 320.
        assert_eq!(glass.strip(pixels(600, 1.0)).width(), 280);
        let fractional = glass.strip(pixels(1800, 1.5));
        assert_eq!(fractional.width(), 600);
        assert_eq!(fractional.filter().blur_radius(), 66.0);
    }

    #[test]
    fn a_strip_ends_on_the_pixel_edge_the_surface_rounds_the_column_to() {
        let glass = ColumnGlass {
            column: StartColumn {
                width: 301,
                width_min: 200,
                surface_width_min: 320,
            },
            look: GlassLook::SMOKED,
            strength: 1.0,
        };
        // At 125% the column's edge lies at 376.25 framebuffer pixels from a canvas whose origin
        // lies on a pixel, and at 376.5 from one whose origin lies a quarter pixel in.
        let scale = FramebufferScale::from_surface_scale(1.25).unwrap();
        let aligned = SurfacePixels::aligned(2000, 1000, scale).unwrap();
        assert_eq!(glass.strip(aligned).width(), 376);
        let shifted = scale.device_span(0.2, 1600.0);
        let shifted = SurfacePixels::from_device_spans(shifted, shifted, scale).unwrap();
        assert_eq!(glass.strip(shifted).width(), 377);
    }

    #[test]
    fn a_bands_pane_spans_the_surface_below_its_top_edge_in_physical_pixels() {
        let band = BandGlass {
            height: 80,
            look: GlassLook::SMOKED,
        };
        let pixels = |height| {
            SurfacePixels::aligned(
                2400,
                height,
                FramebufferScale::from_surface_scale(2.0).unwrap(),
            )
            .unwrap()
        };
        let pane = band.pane(pixels(1200));
        assert_eq!(
            pane.rect(),
            GlassRect {
                x: 0,
                y: 0,
                width: 2400,
                height: 160,
            }
        );
        assert_eq!(pane.corner_radius(), 0);
        assert_eq!(pane.filter().blur_radius(), 88.0);
        assert_eq!(pane.strength(), 1.0);
        assert_eq!(band.inset(pixels(1200)), 160);
        assert_eq!(band.inset(pixels(100)), 100);
    }

    #[test]
    fn a_panels_pane_covers_the_panel_in_physical_pixels() {
        let glass = PanelGlass {
            rect: LayerRect {
                x: 120.0,
                y: 40.5,
                width: 220.0,
                height: 300.0,
            },
            corner_radius: 16.0,
            look: GlassLook::SMOKED,
            strength: 0.75,
        };
        let pane = glass.pane(
            SurfacePixels::aligned(
                2400,
                1200,
                FramebufferScale::from_surface_scale(2.0).unwrap(),
            )
            .unwrap(),
        );
        assert_eq!(
            pane.rect(),
            GlassRect {
                x: 240,
                y: 81,
                width: 440,
                height: 600,
            }
        );
        assert_eq!(pane.corner_radius(), 32);
        assert_eq!(pane.filter().blur_radius(), 88.0);
        assert_eq!(pane.strength(), 0.75);
    }
}
