//! Braille Patterns, U+2800 to U+28FF.
//!
//! Ported from Ghostty 1.3.1's `src/font/sprite/draw/braille.zig` (see `LICENSE-GHOSTTY`).

use super::canvas::{Canvas, Shade, signed};
use crate::metrics::CellMetrics;

/// Dots in the order of the pattern's bits: the left column top to the third row, the right
/// column top to the third row, then the bottom row left and right.
const DOTS: [(usize, usize); 8] = [
    (0, 0),
    (0, 1),
    (0, 2),
    (1, 0),
    (1, 1),
    (1, 2),
    (0, 3),
    (1, 3),
];

/// Sizes dots from the canvas alone, so wide cells spread them out.
pub(super) fn draw(codepoint: u32, canvas: &mut Canvas, _metrics: &CellMetrics) {
    let width = signed(canvas.width());
    let height = signed(canvas.height());

    let mut dot = (width / 4).min(height / 8);
    let mut x_spacing = width / 4;
    let mut y_spacing = height / 8;
    let mut x_margin = x_spacing.div_euclid(2);
    let mut y_margin = y_spacing.div_euclid(2);
    let mut x_left = width - 2 * x_margin - x_spacing - 2 * dot;
    let mut y_left = height - 2 * y_margin - 3 * y_spacing - 4 * dot;

    // Spend the leftover pixels first on a visible dot, then on margins, spacing, margins
    // again, and finally a larger dot.
    if x_left >= 2 && y_left >= 4 && dot == 0 {
        dot += 1;
        x_left -= 2;
        y_left -= 4;
    }
    if x_left >= 2 && x_margin == 0 {
        x_margin = 1;
        x_left -= 2;
    }
    if y_left >= 2 && y_margin == 0 {
        y_margin = 1;
        y_left -= 2;
    }
    if x_left >= 1 {
        x_spacing += 1;
        x_left -= 1;
    }
    if y_left >= 3 {
        y_spacing += 1;
        y_left -= 3;
    }
    if x_left >= 2 {
        x_margin += 1;
        x_left -= 2;
    }
    if y_left >= 2 {
        y_margin += 1;
        y_left -= 2;
    }
    if x_left >= 2 && y_left >= 4 {
        dot += 1;
    }

    let columns = [x_margin, x_margin + dot + x_spacing];
    let mut rows = [y_margin; 4];
    for row in 1..rows.len() {
        rows[row] = rows[row - 1] + dot + y_spacing;
    }
    let pattern = codepoint & 0xFF;
    for (bit, (column, row)) in DOTS.iter().enumerate() {
        if pattern & (1 << bit) != 0 {
            let (x, y) = (columns[*column], rows[*row]);
            canvas.fill_box(x, y, x + dot, y + dot, Shade::ON);
        }
    }
}
