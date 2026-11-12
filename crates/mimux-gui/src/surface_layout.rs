//! Terminal grids for surface sizes, laid out as Ghostty 1.3.1 lays out its surfaces: the cell of
//! the configured font at the surface's content scale, inside the configured padding. A column
//! over the surface's start edge, as the Agents sidebar is, insets the grid by its width, and a
//! band over its top edge, as the session window's top bar is, by its height; Ghostty has
//! neither, and without them the layout is Ghostty's.

use std::num::{NonZeroU16, NonZeroU32};

use mimux_terminal_engine::{CellPixelSize, GridSize, Padding, SurfaceLayout};
use mimux_terminal_renderer::font::{ContentScale, FontSize};

/// The grid terminals start with before any surface reports its size.
const GRID_INITIAL: (u16, u16) = (80, 24);
/// GTK reports its font resolution, `gtk-xft-dpi`, in 1024ths of a DPI.
const XFT_DPI_UNITS_PER_DPI: f32 = 1024.0;

/// A surface's size in physical pixels.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct SurfacePixels {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) scale: NonZeroU32,
}

/// The cell and configured padding that lay surfaces out at one content scale.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct SurfaceMetrics {
    pub(crate) cell: CellPixelSize,
    /// `window-padding-x` and `window-padding-y` in pixels.
    pub(crate) padding: Padding,
    /// `window-padding-balance`: center the grid instead of leaving the remainder at the far
    /// edges.
    pub(crate) padding_balance: bool,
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

/// Ghostty's content scale for a GTK surface, from `src/apprt/gtk/class/surface.zig`: the widget's
/// integer scale factor times GTK's font resolution over 96 DPI, so text scaling and Xft DPI
/// settings reach the font size. A missing or non-positive font resolution counts as 96 DPI.
pub(crate) fn content_scale(scale_factor: NonZeroU32, gtk_xft_dpi: Option<i32>) -> ContentScale {
    #[expect(
        clippy::cast_precision_loss,
        reason = "Ghostty computes the content scale in single precision"
    )]
    let (scale_factor, xft_scale) = (
        scale_factor.get() as f32,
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
/// it the grid is centered, its top padding limited to the widest left padding a balanced
/// configured padding allows. Either way the layout spans the whole surface, and the left inset
/// joins the left padding after the grid is placed beside it.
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
    let (left, top) = if padding_balance {
        let left = width.saturating_sub(grid_width) / 2;
        let top_limit = explicit
            .left
            .saturating_add(explicit.right)
            .saturating_add(cell.width())
            / 2;
        let top = (pixels.height.saturating_sub(grid_height) / 2).min(top_limit);
        (left, top)
    } else {
        (explicit.left, explicit.top)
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
            scale: NonZeroU32::MIN,
        }
    }

    fn metrics(cell: CellPixelSize, padding: [u32; 4], padding_balance: bool) -> SurfaceMetrics {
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
    fn the_content_scale_multiplies_the_scale_factor_by_the_font_resolution() {
        let scale =
            |factor, xft_dpi| content_scale(NonZeroU32::new(factor).unwrap(), xft_dpi).get();
        assert_eq!(scale(1, None), 1.0);
        assert_eq!(scale(2, None), 2.0);
        assert_eq!(scale(1, Some(96 * 1024)), 1.0);
        assert_eq!(scale(2, Some(96 * 1024)), 2.0);
        // GNOME's 1.25 text scaling factor.
        assert_eq!(scale(1, Some(120 * 1024)), 1.25);
        assert_eq!(scale(2, Some(120 * 1024)), 2.5);
        // GTK reports -1 when no font resolution is set.
        assert_eq!(scale(2, Some(-1)), 2.0);
        assert_eq!(scale(1, Some(0)), 1.0);
    }

    #[test]
    fn the_grid_fills_the_padded_surface_and_the_remainder_pads_the_far_edges() {
        assert_eq!(
            summary(surface_layout(
                pixels(800, 600),
                metrics(cell(8, 16), [2, 2, 2, 2], false)
            )),
            [99, 37, 8, 16, 2, 6, 6, 2]
        );
        assert_eq!(
            summary(surface_layout(
                pixels(800, 600),
                metrics(cell(8, 16), [4, 10, 1, 3], false)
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
                metrics(cell(8, 16), [2, 2, 2, 2], true)
            )),
            [99, 37, 8, 16, 4, 4, 4, 4]
        );
        // 40 pixels remain down, but the top padding stays at most (2 + 2 + 8) / 2.
        assert_eq!(
            summary(surface_layout(
                pixels(800, 632),
                metrics(cell(8, 16), [20, 2, 20, 2], true)
            )),
            [99, 37, 8, 16, 6, 4, 34, 4]
        );
        // An odd remainder leaves its extra pixel at the right.
        assert_eq!(
            summary(surface_layout(
                pixels(801, 600),
                metrics(cell(8, 16), [2, 2, 2, 2], true)
            )),
            [99, 37, 8, 16, 4, 5, 4, 4]
        );
    }

    #[test]
    fn a_surface_smaller_than_one_cell_still_gets_one() {
        assert_eq!(
            summary(surface_layout(
                pixels(3, 0),
                metrics(cell(8, 16), [2, 2, 2, 2], false)
            )),
            [1, 1, 8, 16, 2, 0, 0, 2]
        );
        assert_eq!(
            summary(surface_layout(
                pixels(3, 0),
                metrics(cell(8, 16), [2, 2, 2, 2], true)
            )),
            [1, 1, 8, 16, 0, 0, 0, 0]
        );
    }

    #[test]
    fn an_inset_grid_lies_beside_the_column_as_on_a_narrower_surface() {
        let plain = metrics(cell(8, 16), [2, 2, 2, 2], false);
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
                inset(metrics(cell(8, 16), [2, 2, 2, 2], true), 400)
            )),
            [49, 37, 8, 16, 4, 4, 4, 404]
        );
    }

    #[test]
    fn an_inset_wider_than_the_surface_leaves_one_cell_at_its_far_edge() {
        assert_eq!(
            summary(surface_layout(
                pixels(300, 600),
                inset(metrics(cell(8, 16), [2, 2, 2, 2], false), 400)
            )),
            [1, 37, 8, 16, 2, 0, 6, 302]
        );
    }

    #[test]
    fn a_grid_below_a_band_lies_as_on_a_shorter_surface_with_the_band_in_its_top_padding() {
        for balanced in [false, true] {
            let beside = inset(metrics(cell(8, 16), [2, 2, 2, 2], balanced), 400);
            let shorter = surface_layout(pixels(800, 520), beside);
            let below = surface_layout_below(pixels(800, 600), beside, 80);
            assert_eq!(below.grid, shorter.grid, "balanced {balanced}");
            assert_eq!(below.padding.top, shorter.padding.top + 80);
            assert_eq!(below.padding.bottom, shorter.padding.bottom);
            assert_eq!(below.padding.left, shorter.padding.left);
            assert_eq!(below.padding.right, shorter.padding.right);
        }
        let plain = metrics(cell(8, 16), [2, 2, 2, 2], false);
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
            summary(initial_layout(metrics(cell(10, 19), [5, 2, 5, 2], false))),
            [80, 24, 10, 19, 5, 2, 5, 2]
        );
    }
}
