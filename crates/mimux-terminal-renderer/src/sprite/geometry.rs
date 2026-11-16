//! Line weights, cell fractions, and placement shared by the character sprites.
//!
//! Ported from Ghostty 1.4.0's `src/font/sprite/draw/common.zig` (see `LICENSE-GHOSTTY`).

use std::ops::BitOr;

use super::canvas::{Canvas, Shade, signed};
use crate::metrics::CellMetrics;

/// A line weight.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Thickness {
    Light,
    Heavy,
}

impl Thickness {
    /// The line's height in pixels for the font's box thickness.
    pub(super) fn pixels(self, box_thickness: u32) -> u32 {
        match self {
            Self::Light => box_thickness,
            Self::Heavy => box_thickness.saturating_mul(2),
        }
    }
}

/// Which quadrants of a cell hold a feature.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct Quads(u8);

impl Quads {
    pub(super) const TOP_LEFT: Self = Self(1);
    pub(super) const TOP_RIGHT: Self = Self(1 << 1);
    pub(super) const BOTTOM_LEFT: Self = Self(1 << 2);
    pub(super) const BOTTOM_RIGHT: Self = Self(1 << 3);
    pub(super) const ALL: Self = Self(0b1111);

    pub(super) const fn contains(self, quadrant: Self) -> bool {
        self.0 & quadrant.0 == quadrant.0
    }
}

impl BitOr for Quads {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

/// A corner of a cell.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

/// An edge of a cell.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Edge {
    Top,
    Left,
    Bottom,
    Right,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Horizontal {
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Vertical {
    Top,
    Middle,
    Bottom,
}

/// Where a figure sits in its cell.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Alignment {
    pub(super) horizontal: Horizontal,
    pub(super) vertical: Vertical,
}

impl Alignment {
    pub(super) const UPPER: Self = Self::new(Horizontal::Center, Vertical::Top);
    pub(super) const LOWER: Self = Self::new(Horizontal::Center, Vertical::Bottom);
    pub(super) const LEFT: Self = Self::new(Horizontal::Left, Vertical::Middle);
    pub(super) const RIGHT: Self = Self::new(Horizontal::Right, Vertical::Middle);
    pub(super) const CENTER: Self = Self::new(Horizontal::Center, Vertical::Middle);
    pub(super) const UPPER_LEFT: Self = Self::new(Horizontal::Left, Vertical::Top);
    pub(super) const UPPER_RIGHT: Self = Self::new(Horizontal::Right, Vertical::Top);
    pub(super) const LOWER_LEFT: Self = Self::new(Horizontal::Left, Vertical::Bottom);
    pub(super) const LOWER_RIGHT: Self = Self::new(Horizontal::Right, Vertical::Bottom);

    const fn new(horizontal: Horizontal, vertical: Vertical) -> Self {
        Self {
            horizontal,
            vertical,
        }
    }

    /// The point this alignment names in a `width` by `height` cell.
    pub(super) fn point(self, width: f64, height: f64) -> (f64, f64) {
        let x = match self.horizontal {
            Horizontal::Left => 0.0,
            Horizontal::Center => width / 2.0,
            Horizontal::Right => width,
        };
        let y = match self.vertical {
            Vertical::Top => 0.0,
            Vertical::Middle => height / 2.0,
            Vertical::Bottom => height,
        };
        (x, y)
    }
}

/// A fraction of the way across or down a cell.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Fraction(f64);

impl Fraction {
    pub(super) const ZERO: Self = Self(0.0);
    pub(super) const ONE_QUARTER: Self = Self(0.25);
    pub(super) const ONE_THIRD: Self = Self(1.0 / 3.0);
    pub(super) const HALF: Self = Self(0.5);
    pub(super) const TWO_THIRDS: Self = Self(2.0 / 3.0);
    pub(super) const THREE_QUARTERS: Self = Self(0.75);
    pub(super) const FULL: Self = Self(1.0);

    /// `EIGHTHS[i]` is `i/8`.
    pub(super) const EIGHTHS: [Self; 9] = [
        Self::ZERO,
        Self(0.125),
        Self::ONE_QUARTER,
        Self(0.375),
        Self::HALF,
        Self(0.625),
        Self::THREE_QUARTERS,
        Self(0.875),
        Self::FULL,
    ];

    /// `QUARTERS[i]` is `i/4`.
    pub(super) const QUARTERS: [Self; 5] = [
        Self::ZERO,
        Self::ONE_QUARTER,
        Self::HALF,
        Self::THREE_QUARTERS,
        Self::FULL,
    ];

    /// The pixel where a block starting at this fraction begins. It rounds the complementary
    /// fraction from the far edge, so blocks meeting at a fraction neither overlap nor gap.
    pub(super) fn min(self, size: u32) -> i32 {
        let size = f64::from(size);
        whole(size - ((1.0 - self.0) * size).round())
    }

    /// The pixel where a block ending at this fraction ends.
    pub(super) fn max(self, size: u32) -> i32 {
        whole((self.0 * f64::from(size)).round())
    }

    /// This fraction of `size`, unrounded, for paths.
    pub(super) fn float(self, size: u32) -> f64 {
        self.0 * f64::from(size)
    }
}

/// Converts toward zero, as Zig's `@intFromFloat` does for the values sprites compute.
#[allow(
    clippy::cast_possible_truncation,
    reason = "sprite coordinates are a few cells at most"
)]
pub(super) fn whole(value: f64) -> i32 {
    value as i32
}

/// Fills the part of the cell between two fractions across and two fractions down.
pub(super) fn fill(
    metrics: &CellMetrics,
    canvas: &mut Canvas,
    (x0, x1): (Fraction, Fraction),
    (y0, y1): (Fraction, Fraction),
) {
    canvas.fill_box(
        x0.min(metrics.cell_width),
        y0.min(metrics.cell_height),
        x1.max(metrics.cell_width),
        y1.max(metrics.cell_height),
        Shade::ON,
    );
}

/// A full-height vertical line centered in the cell.
pub(super) fn vline_middle(metrics: &CellMetrics, canvas: &mut Canvas, thickness: Thickness) {
    let pixels = thickness.pixels(metrics.box_thickness);
    vline(
        canvas,
        0,
        signed(metrics.cell_height),
        signed(metrics.cell_width.saturating_sub(pixels) / 2),
        pixels,
    );
}

/// A full-width horizontal line centered in the cell.
pub(super) fn hline_middle(metrics: &CellMetrics, canvas: &mut Canvas, thickness: Thickness) {
    let pixels = thickness.pixels(metrics.box_thickness);
    hline(
        canvas,
        0,
        signed(metrics.cell_width),
        signed(metrics.cell_height.saturating_sub(pixels) / 2),
        pixels,
    );
}

/// A vertical line whose left edge is at `x`, from `y0` to `y1`.
pub(super) fn vline(canvas: &mut Canvas, y0: i32, y1: i32, x: i32, thickness: u32) {
    canvas.fill_box(x, y0, x.saturating_add(signed(thickness)), y1, Shade::ON);
}

/// A horizontal line whose top edge is at `y`, from `x0` to `x1`.
pub(super) fn hline(canvas: &mut Canvas, x0: i32, x1: i32, y: i32, thickness: u32) {
    canvas.fill_box(x0, y, x1, y.saturating_add(signed(thickness)), Shade::ON);
}
