//! Terminal grids for surface sizes, laid out as Ghostty 1.4.0 lays out its surfaces: the cell of
//! the configured font at the surface's content scale, inside the configured padding. A column
//! over the surface's start edge, as the Agents sidebar is, insets the grid by its width, and a
//! band over its top edge, as the session window's top bar is, by its height; Ghostty has
//! neither, and without them the layout is Ghostty's.

use std::num::{NonZeroU16, NonZeroU32};

use mimux_models::ghostty::config::WindowPaddingBalance;
use mimux_terminal_engine::{CellPixelSize, GridSize, Padding, SurfaceLayout, SurfacePoint};
use mimux_terminal_renderer::font::{ContentScale, FontSize};

/// The grid terminals start with before any surface reports its size.
const GRID_INITIAL: (u16, u16) = (80, 24);
/// GTK reports its font resolution, `gtk-xft-dpi`, in 1024ths of a DPI.
const XFT_DPI_UNITS_PER_DPI: f32 = 1024.0;
/// GDK's surface scales are whole 120ths under Wayland's fractional scaling protocol
/// (`wp_fractional_scale_v1`) and whole numbers elsewhere.
const SCALE_DENOMINATOR: u32 = 120;
/// Far above any monitor's scale, so conversions cannot overflow.
const SCALE_NUMERATOR_MAX: u32 = 16 * SCALE_DENOMINATOR;

/// The device pixels a terminal's framebuffer covers, and how the widget it draws lies on them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SurfacePixels {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) scale: FramebufferScale,
    pub(crate) origin: FramebufferOrigin,
}

impl SurfacePixels {
    /// A framebuffer `width` by `height` pixels at `scale` whose corner lies on the widget's
    /// origin; `None` while it is empty.
    #[cfg(test)]
    pub(crate) fn aligned(width: u32, height: u32, scale: FramebufferScale) -> Option<Self> {
        Self::from_device_spans(
            DeviceSpan::aligned(width),
            DeviceSpan::aligned(height),
            scale,
        )
    }

    /// The framebuffer over a widget whose extent on the surface's device pixels is `x` across
    /// and `y` down; `None` while it is empty.
    pub(crate) fn from_device_spans(
        x: DeviceSpan,
        y: DeviceSpan,
        scale: FramebufferScale,
    ) -> Option<Self> {
        (x.length > 0 && y.length > 0).then_some(Self {
            width: x.length,
            height: y.length,
            scale,
            origin: FramebufferOrigin {
                x: x.origin,
                y: y.origin,
            },
        })
    }

    /// The widget's logical point `(x, y)` on the framebuffer.
    #[expect(
        clippy::cast_possible_truncation,
        reason = "surface coordinates fit in f32"
    )]
    pub(crate) fn physical_point(self, x: f64, y: f64) -> SurfacePoint {
        SurfacePoint {
            x: (self.scale.physical_f64(x) + self.origin.x) as f32,
            y: (self.scale.physical_f64(y) + self.origin.y) as f32,
        }
    }

    /// The widget's logical point over the framebuffer's point `(x, y)`.
    pub(crate) fn logical_point(self, x: f64, y: f64) -> (f64, f64) {
        (
            self.scale.logical_f64(x - self.origin.x),
            self.scale.logical_f64(y - self.origin.y),
        )
    }

    /// The framebuffer's pixel edge nearest the widget's logical `x`, within the framebuffer; the
    /// widget's start edge is the framebuffer's.
    pub(crate) fn physical_edge_x(self, x: f64) -> u32 {
        nearest_edge(self.scale.physical_f64(x) + self.origin.x, x, self.width)
    }

    /// The framebuffer's pixel edge nearest the widget's logical `y`, within the framebuffer; the
    /// widget's top edge is the framebuffer's.
    pub(crate) fn physical_edge_y(self, y: f64) -> u32 {
        nearest_edge(self.scale.physical_f64(y) + self.origin.y, y, self.height)
    }

    /// The widget's logical columns, as `(start, length)`, that cover the framebuffer's
    /// `length` columns from `start`.
    pub(crate) fn logical_span_x(self, start: u32, length: u32) -> (i32, i32) {
        self.logical_span(start, length, self.origin.x)
    }

    /// The widget's logical rows, as `(start, length)`, that cover the framebuffer's `length`
    /// rows from `start`.
    pub(crate) fn logical_span_y(self, start: u32, length: u32) -> (i32, i32) {
        self.logical_span(start, length, self.origin.y)
    }

    /// The span's start rounded down and its end up, so it holds every pixel.
    fn logical_span(self, start: u32, length: u32, origin: f64) -> (i32, i32) {
        let logical = |physical: u32| self.scale.logical_f64(f64::from(physical) - origin);
        let first = whole_logical(logical(start).floor());
        if length == 0 {
            return (first, 0);
        }
        let end = whole_logical(logical(start.saturating_add(length)).ceil());
        (first, end.saturating_sub(first))
    }
}

/// The pixel edge nearest `position`, within `0..=length`, or the first for a `logical` position
/// at or before the widget's start.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the edge is clamped to the framebuffer's length"
)]
fn nearest_edge(position: f64, logical: f64, length: u32) -> u32 {
    if logical <= 0.0 {
        return 0;
    }
    position.round().clamp(0.0, f64::from(length)) as u32
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "the value is whole and clamped to i32"
)]
fn whole_logical(value: f64) -> i32 {
    value.clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32
}

/// Where a widget's logical origin lies on the framebuffer drawn over it, in framebuffer pixels.
/// The framebuffer's edges are the widget's rounded to the surface's whole pixels, so the origin
/// lies within half a pixel of its corner.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct FramebufferOrigin {
    x: f64,
    y: f64,
}

/// A widget's extent along one axis of its surface's device pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct DeviceSpan {
    /// The first device pixel the framebuffer covers.
    pub(crate) start: i64,
    /// The device pixels the framebuffer covers.
    pub(crate) length: u32,
    /// Where the widget's start lies past `start`, in device pixels.
    origin: f64,
}

impl DeviceSpan {
    /// `length` pixels from a widget's start on a whole pixel.
    #[cfg(test)]
    const fn aligned(length: u32) -> Self {
        Self {
            start: 0,
            length,
            origin: 0.0,
        }
    }
}

/// The terminal's framebuffer pixels per logical pixel: the scale GDK draws the surface at
/// (`gdk_surface_get_scale`), which is fractional under fractional scaling, such as 1.5 at 150%.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct FramebufferScale {
    /// The scale in 120ths.
    numerator: NonZeroU32,
}

impl FramebufferScale {
    pub(crate) const UNSCALED: Self = Self {
        numerator: NonZeroU32::new(SCALE_DENOMINATOR).unwrap(),
    };

    /// GDK's scale of a surface or monitor, to the nearest 120th; `None` unless it is positive
    /// and finite.
    pub(crate) fn from_surface_scale(scale: f64) -> Option<Self> {
        if !scale.is_finite() || scale <= 0.0 {
            return None;
        }
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "the numerator is clamped to a small positive range"
        )]
        let numerator = (scale * f64::from(SCALE_DENOMINATOR))
            .round()
            .clamp(1.0, f64::from(SCALE_NUMERATOR_MAX)) as u32;
        NonZeroU32::new(numerator).map(|numerator| Self { numerator })
    }

    /// Physical pixels per logical pixel.
    pub(crate) fn factor(self) -> f64 {
        f64::from(self.numerator.get()) / f64::from(SCALE_DENOMINATOR)
    }

    /// The logical pixel holding physical pixel `physical`.
    pub(crate) fn logical_floor(self, physical: u32) -> u32 {
        let scaled = u64::from(physical) * u64::from(SCALE_DENOMINATOR);
        saturating_u32(scaled / u64::from(self.numerator.get()))
    }

    /// The logical pixels that cover `physical` pixels.
    pub(crate) fn logical_ceil(self, physical: u32) -> u32 {
        let scaled = u64::from(physical) * u64::from(SCALE_DENOMINATOR);
        saturating_u32(scaled.div_ceil(u64::from(self.numerator.get())))
    }

    /// A logical length in physical pixels.
    pub(crate) fn physical_f64(self, logical: f64) -> f64 {
        logical * self.factor()
    }

    /// A physical length in logical pixels.
    pub(crate) fn logical_f64(self, physical: f64) -> f64 {
        physical / self.factor()
    }

    /// The device pixels covering the `length` logical pixels from `start` on a surface: both
    /// edges rounded to the nearest whole pixel, so a framebuffer drawn over them maps one texel
    /// to each pixel.
    pub(crate) fn device_span(self, start: f64, length: f64) -> DeviceSpan {
        let first = self.physical_f64(start).round();
        let end = self.physical_f64(start + length).round();
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "both values are whole and clamped to their types"
        )]
        let (start_pixel, length) = (
            first.clamp(-f64::from(u32::MAX), f64::from(u32::MAX)) as i64,
            (end - first).clamp(0.0, f64::from(u32::MAX)) as u32,
        );
        DeviceSpan {
            start: start_pixel,
            length,
            origin: self.physical_f64(start) - first,
        }
    }
}

fn saturating_u32(value: u64) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

/// The cell and configured padding that lay surfaces out at one content scale.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct SurfaceMetrics {
    pub(crate) cell: CellPixelSize,
    /// `window-padding-x` and `window-padding-y` in pixels.
    pub(crate) padding: Padding,
    /// `window-padding-balance`: whether the grid is centered instead of leaving the remainder
    /// at the far edges, and whether its top padding is limited.
    pub(crate) padding_balance: WindowPaddingBalance,
    /// The width a column over the surface's start edge covers, in pixels: the grid and its
    /// padding lie beside it, as on a surface that much narrower.
    pub(crate) inset_left: u32,
}

/// A column over a surface's start edge, such as the Agents sidebar, in logical pixels.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct StartColumn {
    /// The width the column asks for; 0 without a column.
    pub(crate) width: u32,
    /// The least width the column takes, however narrow the surface.
    pub(crate) width_min: u32,
    /// The width the column leaves the surface beside it while it can.
    pub(crate) surface_width_min: u32,
}

impl StartColumn {
    /// The column's width over a surface `surface_width` logical pixels wide: the width it asks
    /// for, narrowed to leave the surface its minimum, but never below its own.
    pub(crate) fn width_beside(self, surface_width: u32) -> u32 {
        if self.width == 0 {
            return 0;
        }
        self.width
            .min(surface_width.saturating_sub(self.surface_width_min))
            .max(self.width_min)
    }
}

/// Ghostty's content scale for a GTK surface, from `src/apprt/gtk/class/surface.zig`: the
/// framebuffer's scale times GTK's font resolution over 96 DPI, so text scaling and Xft DPI
/// settings reach the font size. A missing or non-positive font resolution counts as 96 DPI.
pub(crate) fn content_scale(scale: FramebufferScale, gtk_xft_dpi: Option<i32>) -> ContentScale {
    #[expect(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        reason = "Ghostty computes the content scale in single precision"
    )]
    let (scale_factor, xft_scale) = (
        scale.factor() as f32,
        gtk_xft_dpi.filter(|dpi| *dpi > 0).map_or(1.0, |dpi| {
            dpi as f32 / XFT_DPI_UNITS_PER_DPI / f32::from(FontSize::DEFAULT_DPI)
        }),
    );
    ContentScale::new(scale_factor * xft_scale).unwrap_or(ContentScale::UNSCALED)
}

/// The layout terminals start with until a shown surface reports its size.
pub(crate) fn initial_layout(metrics: SurfaceMetrics) -> SurfaceLayout {
    let (columns, rows) = GRID_INITIAL;
    SurfaceLayout {
        grid: GridSize::new(
            NonZeroU16::new(columns).unwrap_or(NonZeroU16::MIN),
            NonZeroU16::new(rows).unwrap_or(NonZeroU16::MIN),
        ),
        cell: metrics.cell,
        padding: metrics.padding,
    }
}

/// The largest grid that fits inside the padding, with at least one cell, following Ghostty's
/// `src/renderer/size.zig`. Without balance the remainder pads the right and bottom edges; with
/// it the grid is centered, and [`WindowPaddingBalance::TopLimited`] limits its top padding to
/// the widest left padding a balanced configured padding allows. Either way the layout spans the
/// whole surface, and the left inset joins the left padding after the grid is placed beside it.
pub(crate) fn surface_layout(pixels: SurfacePixels, metrics: SurfaceMetrics) -> SurfaceLayout {
    let SurfaceMetrics {
        cell,
        padding: explicit,
        padding_balance,
        inset_left,
    } = metrics;
    let inset_left = inset_left.min(pixels.width);
    let width = pixels.width - inset_left;
    let columns = cells_fitting(
        width,
        explicit.left.saturating_add(explicit.right),
        cell.width(),
    );
    let rows = cells_fitting(
        pixels.height,
        explicit.top.saturating_add(explicit.bottom),
        cell.height(),
    );
    let grid_width = u32::from(columns.get()).saturating_mul(cell.width());
    let grid_height = u32::from(rows.get()).saturating_mul(cell.height());
    let centered_left = width.saturating_sub(grid_width) / 2;
    let centered_top = pixels.height.saturating_sub(grid_height) / 2;
    let (left, top) = match padding_balance {
        WindowPaddingBalance::Disabled => (explicit.left, explicit.top),
        WindowPaddingBalance::Equal => (centered_left, centered_top),
        WindowPaddingBalance::TopLimited => {
            let top_limit = explicit
                .left
                .saturating_add(explicit.right)
                .saturating_add(cell.width())
                / 2;
            (centered_left, centered_top.min(top_limit))
        }
    };
    let left = left.saturating_add(inset_left);
    SurfaceLayout {
        grid: GridSize::new(columns, rows),
        cell,
        padding: Padding {
            top,
            right: pixels.width.saturating_sub(left.saturating_add(grid_width)),
            bottom: pixels
                .height
                .saturating_sub(top.saturating_add(grid_height)),
            left,
        },
    }
}

/// [`surface_layout`] beneath a band over the surface's top edge `inset_top` pixels tall, as the
/// session window's top bar lies over its terminal: the grid and its padding lie below the band,
/// as on a surface that much shorter, and the band joins the top padding.
pub(crate) fn surface_layout_below(
    pixels: SurfacePixels,
    metrics: SurfaceMetrics,
    inset_top: u32,
) -> SurfaceLayout {
    let inset_top = inset_top.min(pixels.height);
    let below = SurfacePixels {
        height: pixels.height - inset_top,
        ..pixels
    };
    let mut layout = surface_layout(below, metrics);
    layout.padding.top = layout.padding.top.saturating_add(inset_top);
    layout
}

fn cells_fitting(length: u32, padding: u32, cell: u32) -> NonZeroU16 {
    let cells = length.saturating_sub(padding) / cell;
    NonZeroU16::new(u16::try_from(cells).unwrap_or(u16::MAX)).unwrap_or(NonZeroU16::MIN)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(width: u32, height: u32) -> CellPixelSize {
        CellPixelSize::new(
            NonZeroU32::new(width).unwrap(),
            NonZeroU32::new(height).unwrap(),
        )
    }

    fn pixels(width: u32, height: u32) -> SurfacePixels {
        SurfacePixels {
            width,
            height,
            scale: FramebufferScale::UNSCALED,
            origin: FramebufferOrigin::default(),
        }
    }

    fn scale(factor: f64) -> FramebufferScale {
        FramebufferScale::from_surface_scale(factor).unwrap()
    }

    /// The framebuffer over a widget `size` logical pixels square whose origin lies at `start`
    /// on a surface at `factor`.
    fn placed(factor: f64, start: f64, size: f64) -> SurfacePixels {
        let scale = scale(factor);
        let span = scale.device_span(start, size);
        SurfacePixels::from_device_spans(span, span, scale).unwrap()
    }

    fn metrics(
        cell: CellPixelSize,
        padding: [u32; 4],
        padding_balance: WindowPaddingBalance,
    ) -> SurfaceMetrics {
        let [top, right, bottom, left] = padding;
        SurfaceMetrics {
            cell,
            padding: Padding {
                top,
                right,
                bottom,
                left,
            },
            padding_balance,
            inset_left: 0,
        }
    }

    fn inset(metrics: SurfaceMetrics, inset_left: u32) -> SurfaceMetrics {
        SurfaceMetrics {
            inset_left,
            ..metrics
        }
    }

    fn summary(layout: SurfaceLayout) -> [u32; 8] {
        [
            u32::from(layout.grid.columns()),
            u32::from(layout.grid.rows()),
            layout.cell.width(),
            layout.cell.height(),
            layout.padding.top,
            layout.padding.right,
            layout.padding.bottom,
            layout.padding.left,
        ]
    }

    #[test]
    fn the_content_scale_multiplies_the_surface_scale_by_the_font_resolution() {
        let scale = |factor, xft_dpi| content_scale(scale(factor), xft_dpi).get();
        assert_eq!(scale(1.0, None), 1.0);
        assert_eq!(scale(2.0, None), 2.0);
        assert_eq!(scale(1.25, None), 1.25);
        assert_eq!(scale(1.5, None), 1.5);
        assert_eq!(scale(1.0, Some(96 * 1024)), 1.0);
        assert_eq!(scale(2.0, Some(96 * 1024)), 2.0);
        // GNOME's 1.25 text scaling factor.
        assert_eq!(scale(1.0, Some(120 * 1024)), 1.25);
        assert_eq!(scale(2.0, Some(120 * 1024)), 2.5);
        assert_eq!(scale(1.5, Some(120 * 1024)), 1.875);
        // GTK reports -1 when no font resolution is set.
        assert_eq!(scale(2.0, Some(-1)), 2.0);
        assert_eq!(scale(1.0, Some(0)), 1.0);
    }

    #[test]
    fn a_surface_scale_is_a_positive_number_of_120ths() {
        for invalid in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(FramebufferScale::from_surface_scale(invalid), None);
        }
        assert_eq!(scale(1.5).factor(), 1.5);
        // Mutter offers 4/3 as the nearest single-precision value.
        assert_eq!(scale(1.333_333_373_069_763_2).factor(), 160.0 / 120.0);
        assert_eq!(scale(1.0), FramebufferScale::UNSCALED);
    }

    #[test]
    fn lengths_convert_at_fractional_scales() {
        assert_eq!(scale(1.5).logical_floor(151), 100);
        assert_eq!(scale(1.5).logical_ceil(151), 101);
        assert_eq!(scale(1.5).logical_ceil(150), 100);
        assert_eq!(scale(1.25).physical_f64(-2.0), -2.5);
        assert_eq!(scale(1.25).logical_f64(15.0), 12.0);
    }

    #[test]
    fn a_widget_covers_the_device_pixels_its_rounded_edges_bound() {
        // At 150%, a widget 100 logical pixels wide from 23 spans 34.5 to 184.5: its framebuffer
        // covers pixels 35 to 184, with the widget's origin half a pixel before its first.
        let span = scale(1.5).device_span(23.0, 100.0);
        assert_eq!((span.start, span.length), (35, 150));
        assert_eq!(span.origin, -0.5);
        let span = scale(1.25).device_span(3.0, 100.0);
        assert_eq!((span.start, span.length), (4, 125));
        assert_eq!(span.origin, -0.25);
        let span = scale(2.0).device_span(23.0, 100.0);
        assert_eq!((span.start, span.length, span.origin), (46, 200, 0.0));
        assert_eq!(scale(1.5).device_span(3.0, 0.0).length, 0);
    }

    #[test]
    fn a_logical_pointer_lands_on_framebuffer_pixels() {
        let unscaled = pixels(100, 100);
        assert_eq!(
            unscaled.physical_point(10.25, 3.5),
            SurfacePoint { x: 10.25, y: 3.5 }
        );
        let double = SurfacePixels::aligned(200, 200, scale(2.0)).unwrap();
        assert_eq!(
            double.physical_point(10.25, 3.5),
            SurfacePoint { x: 20.5, y: 7.0 }
        );
        // The widget's origin lies half a pixel before the framebuffer's first.
        let shifted = placed(1.5, 23.0, 100.0);
        assert_eq!(
            shifted.physical_point(10.0, 1.0),
            SurfacePoint { x: 14.5, y: 1.0 }
        );
        assert_eq!(shifted.logical_point(14.5, 1.0), (10.0, 1.0));
    }

    #[test]
    fn a_logical_edge_lands_on_the_pixel_edge_the_surface_rounds_it_to() {
        // The widget's logical 7 lies at 23 + 7 = 30 on the surface, 45 at 150%, which is the
        // framebuffer's 10th pixel edge from its first pixel, 35.
        let shifted = placed(1.5, 23.0, 100.0);
        assert_eq!(shifted.physical_edge_x(7.0), 10);
        assert_eq!(shifted.physical_edge_y(8.0), 12);
        assert_eq!(shifted.physical_edge_x(-4.0), 0);
        // A widget starting half a pixel past a pixel edge still starts its framebuffer there.
        let past_half = placed(1.5, -1.0, 100.0);
        assert_eq!(past_half.physical_edge_x(0.0), 0);
        assert_eq!(past_half.physical_edge_x(1.0), 2);
        assert_eq!(shifted.physical_edge_x(400.0), 150);
        assert_eq!(pixels(100, 100).physical_edge_x(7.0), 7);
    }

    #[test]
    fn a_logical_span_covers_every_physical_pixel_of_its_span() {
        // 15 physical pixels from pixel 5 lie within logical pixels 2 through 9 at 2x.
        let double = SurfacePixels::aligned(200, 200, scale(2.0)).unwrap();
        assert_eq!(double.logical_span_x(5, 15), (2, 8));
        assert_eq!(double.logical_span_y(4, 16), (2, 8));
        let triple = SurfacePixels::aligned(300, 300, scale(3.0)).unwrap();
        assert_eq!(triple.logical_span_x(5, 15), (1, 6));
        assert_eq!(pixels(100, 100).logical_span_x(5, 15), (5, 15));
        assert_eq!(double.logical_span_x(5, 0), (2, 0));
        // At 150% with the widget's origin half a pixel before the first, pixels 10 to 24 lie
        // within logical pixels 7 to 16.
        let shifted = placed(1.5, 23.0, 100.0);
        assert_eq!(shifted.logical_span_x(10, 15), (7, 10));
    }

    #[test]
    fn the_grid_fills_the_padded_surface_and_the_remainder_pads_the_far_edges() {
        assert_eq!(
            summary(surface_layout(
                pixels(800, 600),
                metrics(cell(8, 16), [2, 2, 2, 2], WindowPaddingBalance::Disabled)
            )),
            [99, 37, 8, 16, 2, 6, 6, 2]
        );
        assert_eq!(
            summary(surface_layout(
                pixels(800, 600),
                metrics(cell(8, 16), [4, 10, 1, 3], WindowPaddingBalance::Disabled)
            )),
            [98, 37, 8, 16, 4, 13, 4, 3]
        );
    }

    #[test]
    fn balanced_padding_centers_the_grid_and_limits_its_top_padding() {
        // 99 columns leave 8 pixels across and 37 rows leave 8 down.
        assert_eq!(
            summary(surface_layout(
                pixels(800, 600),
                metrics(cell(8, 16), [2, 2, 2, 2], WindowPaddingBalance::TopLimited)
            )),
            [99, 37, 8, 16, 4, 4, 4, 4]
        );
        // 40 pixels remain down, but the top padding stays at most (2 + 2 + 8) / 2.
        assert_eq!(
            summary(surface_layout(
                pixels(800, 632),
                metrics(
                    cell(8, 16),
                    [20, 2, 20, 2],
                    WindowPaddingBalance::TopLimited
                )
            )),
            [99, 37, 8, 16, 6, 4, 34, 4]
        );
        // An odd remainder leaves its extra pixel at the right.
        assert_eq!(
            summary(surface_layout(
                pixels(801, 600),
                metrics(cell(8, 16), [2, 2, 2, 2], WindowPaddingBalance::TopLimited)
            )),
            [99, 37, 8, 16, 4, 5, 4, 4]
        );
    }

    #[test]
    fn equal_padding_centers_the_grid_without_limiting_its_top_padding() {
        // 40 pixels remain down, split evenly however small the configured side padding is.
        assert_eq!(
            summary(surface_layout(
                pixels(800, 632),
                metrics(cell(8, 16), [20, 2, 20, 2], WindowPaddingBalance::Equal)
            )),
            [99, 37, 8, 16, 20, 4, 20, 4]
        );
        // An odd remainder leaves its extra pixel at the right and the bottom.
        assert_eq!(
            summary(surface_layout(
                pixels(801, 601),
                metrics(cell(8, 16), [2, 2, 2, 2], WindowPaddingBalance::Equal)
            )),
            [99, 37, 8, 16, 4, 5, 5, 4]
        );
    }

    #[test]
    fn a_surface_smaller_than_one_cell_still_gets_one() {
        assert_eq!(
            summary(surface_layout(
                pixels(3, 0),
                metrics(cell(8, 16), [2, 2, 2, 2], WindowPaddingBalance::Disabled)
            )),
            [1, 1, 8, 16, 2, 0, 0, 2]
        );
        assert_eq!(
            summary(surface_layout(
                pixels(3, 0),
                metrics(cell(8, 16), [2, 2, 2, 2], WindowPaddingBalance::TopLimited)
            )),
            [1, 1, 8, 16, 0, 0, 0, 0]
        );
    }

    #[test]
    fn an_inset_grid_lies_beside_the_column_as_on_a_narrower_surface() {
        let plain = metrics(cell(8, 16), [2, 2, 2, 2], WindowPaddingBalance::Disabled);
        // 800 pixels less a 400-pixel column fit 49 columns, with 6 pixels left at the right.
        assert_eq!(
            summary(surface_layout(pixels(800, 600), inset(plain, 400))),
            [49, 37, 8, 16, 2, 6, 6, 402]
        );
        let narrower = surface_layout(pixels(400, 600), plain);
        let beside = surface_layout(pixels(800, 600), inset(plain, 400));
        assert_eq!(beside.grid, narrower.grid);
        assert_eq!(beside.padding.left, narrower.padding.left + 400);
        assert_eq!(beside.padding.right, narrower.padding.right);
    }

    #[test]
    fn balanced_padding_centers_an_inset_grid_beside_the_column() {
        // 49 columns leave 8 of the 400 pixels beside the column, 4 on each side of the grid.
        assert_eq!(
            summary(surface_layout(
                pixels(800, 600),
                inset(
                    metrics(cell(8, 16), [2, 2, 2, 2], WindowPaddingBalance::TopLimited),
                    400
                )
            )),
            [49, 37, 8, 16, 4, 4, 4, 404]
        );
    }

    #[test]
    fn an_inset_wider_than_the_surface_leaves_one_cell_at_its_far_edge() {
        assert_eq!(
            summary(surface_layout(
                pixels(300, 600),
                inset(
                    metrics(cell(8, 16), [2, 2, 2, 2], WindowPaddingBalance::Disabled),
                    400
                )
            )),
            [1, 37, 8, 16, 2, 0, 6, 302]
        );
    }

    #[test]
    fn a_grid_below_a_band_lies_as_on_a_shorter_surface_with_the_band_in_its_top_padding() {
        for balance in [
            WindowPaddingBalance::Disabled,
            WindowPaddingBalance::TopLimited,
            WindowPaddingBalance::Equal,
        ] {
            let beside = inset(metrics(cell(8, 16), [2, 2, 2, 2], balance), 400);
            let shorter = surface_layout(pixels(800, 520), beside);
            let below = surface_layout_below(pixels(800, 600), beside, 80);
            assert_eq!(below.grid, shorter.grid, "{balance:?}");
            assert_eq!(below.padding.top, shorter.padding.top + 80);
            assert_eq!(below.padding.bottom, shorter.padding.bottom);
            assert_eq!(below.padding.left, shorter.padding.left);
            assert_eq!(below.padding.right, shorter.padding.right);
        }
        let plain = metrics(cell(8, 16), [2, 2, 2, 2], WindowPaddingBalance::Disabled);
        assert_eq!(
            surface_layout_below(pixels(800, 600), plain, 0),
            surface_layout(pixels(800, 600), plain)
        );
        // A band taller than the surface covers it whole, leaving the grid of a surface no taller.
        let covered = surface_layout_below(pixels(800, 60), plain, 100);
        let flat = surface_layout(pixels(800, 0), plain);
        assert_eq!(covered.grid, flat.grid);
        assert_eq!(covered.padding.top, flat.padding.top + 60);
    }

    #[test]
    fn a_column_keeps_the_surface_its_minimum_but_never_drops_below_its_own() {
        let column = StartColumn {
            width: 400,
            width_min: 200,
            surface_width_min: 320,
        };
        assert_eq!(column.width_beside(1200), 400);
        assert_eq!(column.width_beside(600), 280);
        assert_eq!(column.width_beside(400), 200);
        assert_eq!(StartColumn { width: 0, ..column }.width_beside(1200), 0);
        assert_eq!(StartColumn::default().width_beside(1200), 0);
    }

    #[test]
    fn terminals_start_at_eighty_by_twenty_four_inside_the_configured_padding() {
        assert_eq!(
            summary(initial_layout(metrics(
                cell(10, 19),
                [5, 2, 5, 2],
                WindowPaddingBalance::Disabled
            ))),
            [80, 24, 10, 19, 5, 2, 5, 2]
        );
    }
}
