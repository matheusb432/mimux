//! Terminal grids for surface sizes, laid out as Ghostty 1.3.1 lays out its surfaces: the cell of
//! the configured font at the surface's content scale, inside the configured padding.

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
/// configured padding allows. Either way the layout spans the whole surface.
pub(crate) fn surface_layout(pixels: SurfacePixels, metrics: SurfaceMetrics) -> SurfaceLayout {
    let SurfaceMetrics {
        cell,
        padding: explicit,
        padding_balance,
    } = metrics;
    let columns = cells_fitting(
        pixels.width,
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
        let left = pixels.width.saturating_sub(grid_width) / 2;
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
    fn terminals_start_at_eighty_by_twenty_four_inside_the_configured_padding() {
        assert_eq!(
            summary(initial_layout(metrics(cell(10, 19), [5, 2, 5, 2], false))),
            [80, 24, 10, 19, 5, 2, 5, 2]
        );
    }
}
