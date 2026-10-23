//! Block Elements, U+2580 to U+259F.
//!
//! Ported from Ghostty 1.3.1's `src/font/sprite/draw/block.zig` (see `LICENSE-GHOSTTY`).

use super::{
    canvas::{Canvas, Shade, signed},
    geometry::{Alignment, Fraction, Horizontal, Quads, Vertical, fill, whole},
};
use crate::metrics::CellMetrics;

pub(super) const ONE_EIGHTH: f64 = 0.125;
pub(super) const ONE_QUARTER: f64 = 0.25;
pub(super) const ONE_THIRD: f64 = 1.0 / 3.0;
pub(super) const THREE_EIGHTHS: f64 = 0.375;
pub(super) const HALF: f64 = 0.5;
pub(super) const FIVE_EIGHTHS: f64 = 0.625;
pub(super) const TWO_THIRDS: f64 = 2.0 / 3.0;
pub(super) const THREE_QUARTERS: f64 = 0.75;
pub(super) const SEVEN_EIGHTHS: f64 = 0.875;

pub(super) fn draw(codepoint: u32, canvas: &mut Canvas, metrics: &CellMetrics) {
    const TOP_LEFT: Quads = Quads::TOP_LEFT;
    const TOP_RIGHT: Quads = Quads::TOP_RIGHT;
    const BOTTOM_LEFT: Quads = Quads::BOTTOM_LEFT;
    const BOTTOM_RIGHT: Quads = Quads::BOTTOM_RIGHT;
    match codepoint {
        0x2580 => block(metrics, canvas, Alignment::UPPER, 1.0, HALF),
        0x2581 => block(metrics, canvas, Alignment::LOWER, 1.0, ONE_EIGHTH),
        0x2582 => block(metrics, canvas, Alignment::LOWER, 1.0, ONE_QUARTER),
        0x2583 => block(metrics, canvas, Alignment::LOWER, 1.0, THREE_EIGHTHS),
        0x2584 => block(metrics, canvas, Alignment::LOWER, 1.0, HALF),
        0x2585 => block(metrics, canvas, Alignment::LOWER, 1.0, FIVE_EIGHTHS),
        0x2586 => block(metrics, canvas, Alignment::LOWER, 1.0, THREE_QUARTERS),
        0x2587 => block(metrics, canvas, Alignment::LOWER, 1.0, SEVEN_EIGHTHS),
        0x2588 => full_block_shade(metrics, canvas, Shade::ON),
        0x2589 => block(metrics, canvas, Alignment::LEFT, SEVEN_EIGHTHS, 1.0),
        0x258A => block(metrics, canvas, Alignment::LEFT, THREE_QUARTERS, 1.0),
        0x258B => block(metrics, canvas, Alignment::LEFT, FIVE_EIGHTHS, 1.0),
        0x258C => block(metrics, canvas, Alignment::LEFT, HALF, 1.0),
        0x258D => block(metrics, canvas, Alignment::LEFT, THREE_EIGHTHS, 1.0),
        0x258E => block(metrics, canvas, Alignment::LEFT, ONE_QUARTER, 1.0),
        0x258F => block(metrics, canvas, Alignment::LEFT, ONE_EIGHTH, 1.0),
        0x2590 => block(metrics, canvas, Alignment::RIGHT, HALF, 1.0),
        0x2591 => full_block_shade(metrics, canvas, Shade::LIGHT),
        0x2592 => full_block_shade(metrics, canvas, Shade::MEDIUM),
        0x2593 => full_block_shade(metrics, canvas, Shade::DARK),
        0x2594 => block(metrics, canvas, Alignment::UPPER, 1.0, ONE_EIGHTH),
        0x2595 => block(metrics, canvas, Alignment::RIGHT, ONE_EIGHTH, 1.0),
        0x2596 => quadrant(metrics, canvas, BOTTOM_LEFT),
        0x2597 => quadrant(metrics, canvas, BOTTOM_RIGHT),
        0x2598 => quadrant(metrics, canvas, TOP_LEFT),
        0x2599 => quadrant(metrics, canvas, TOP_LEFT | BOTTOM_LEFT | BOTTOM_RIGHT),
        0x259A => quadrant(metrics, canvas, TOP_LEFT | BOTTOM_RIGHT),
        0x259B => quadrant(metrics, canvas, TOP_LEFT | TOP_RIGHT | BOTTOM_LEFT),
        0x259C => quadrant(metrics, canvas, TOP_LEFT | TOP_RIGHT | BOTTOM_RIGHT),
        0x259D => quadrant(metrics, canvas, TOP_RIGHT),
        0x259E => quadrant(metrics, canvas, TOP_RIGHT | BOTTOM_LEFT),
        0x259F => quadrant(metrics, canvas, TOP_RIGHT | BOTTOM_LEFT | BOTTOM_RIGHT),
        _ => {}
    }
}

/// A solid block `width` and `height` fractions of the cell, placed by `alignment`.
pub(super) fn block(
    metrics: &CellMetrics,
    canvas: &mut Canvas,
    alignment: Alignment,
    width: f64,
    height: f64,
) {
    block_shade(metrics, canvas, alignment, (width, height), Shade::ON);
}

pub(super) fn block_shade(
    metrics: &CellMetrics,
    canvas: &mut Canvas,
    alignment: Alignment,
    (width, height): (f64, f64),
    shade: u8,
) {
    let cell_width = signed(metrics.cell_width);
    let cell_height = signed(metrics.cell_height);
    let block_width = whole((f64::from(metrics.cell_width) * width).round());
    let block_height = whole((f64::from(metrics.cell_height) * height).round());
    let x = match alignment.horizontal {
        Horizontal::Left => 0,
        Horizontal::Right => cell_width - block_width,
        Horizontal::Center => (cell_width - block_width) / 2,
    };
    let y = match alignment.vertical {
        Vertical::Top => 0,
        Vertical::Bottom => cell_height - block_height,
        Vertical::Middle => (cell_height - block_height) / 2,
    };
    canvas.fill_rect(x, y, block_width, block_height, shade);
}

pub(super) fn full_block_shade(metrics: &CellMetrics, canvas: &mut Canvas, shade: u8) {
    canvas.fill_box(
        0,
        0,
        signed(metrics.cell_width),
        signed(metrics.cell_height),
        shade,
    );
}

fn quadrant(metrics: &CellMetrics, canvas: &mut Canvas, quads: Quads) {
    let left = (Fraction::ZERO, Fraction::HALF);
    let right = (Fraction::HALF, Fraction::FULL);
    let top = (Fraction::ZERO, Fraction::HALF);
    let bottom = (Fraction::HALF, Fraction::FULL);
    for (quadrant, columns, rows) in [
        (Quads::TOP_LEFT, left, top),
        (Quads::TOP_RIGHT, right, top),
        (Quads::BOTTOM_LEFT, left, bottom),
        (Quads::BOTTOM_RIGHT, right, bottom),
    ] {
        if quads.contains(quadrant) {
            fill(metrics, canvas, columns, rows);
        }
    }
}
