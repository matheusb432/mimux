//! Symbols for Legacy Computing, U+1FB00 to U+1FBEF: sextants, smooth mosaics, eighth blocks,
//! fills, diagonals, and circle segments.
//!
//! Ported from Ghostty 1.3.1's `src/font/sprite/draw/symbols_for_legacy_computing.zig` (see
//! `LICENSE-GHOSTTY`).

use tiny_skia::LineCap;

use super::{
    block_elements::{
        FIVE_EIGHTHS, HALF, ONE_EIGHTH, ONE_QUARTER, ONE_THIRD, SEVEN_EIGHTHS, THREE_EIGHTHS,
        THREE_QUARTERS, TWO_THIRDS, block, block_shade, full_block_shade,
    },
    box_drawing::{Lines, Style, light_diagonal_cross, lines_char},
    canvas::{Canvas, Shade, SpritePath, signed},
    geometric_shapes::corner_triangle_shade,
    geometry::{Alignment, Corner, Edge, Fraction, Quads, Thickness, fill, whole},
};
use crate::metrics::CellMetrics;

pub(super) fn draw(codepoint: u32, canvas: &mut Canvas, metrics: &CellMetrics) {
    match codepoint {
        0x1FB00..=0x1FB3B => sextant(codepoint, canvas, metrics),
        0x1FB3C..=0x1FB67 => smooth_mosaic(codepoint, canvas, metrics),
        0x1FB68..=0x1FB6B => {
            edge_triangle(metrics, canvas, EDGES[(codepoint - 0x1FB68) as usize]);
            canvas.invert();
            canvas.clip_to_cells();
        }
        0x1FB6C..=0x1FB6F => edge_triangle(metrics, canvas, EDGES[(codepoint - 0x1FB6C) as usize]),
        0x1FB70..=0x1FB75 => vertical_eighth(codepoint + 1 - 0x1FB70, canvas, metrics),
        0x1FB76..=0x1FB7B => horizontal_eighth(codepoint + 1 - 0x1FB76, canvas, metrics),
        0x1FB7C..=0x1FB97 => blocks(codepoint, canvas, metrics),
        0x1FB98 => diagonal_fill(canvas, metrics, Diagonal::UpperLeftToLowerRight),
        0x1FB99 => diagonal_fill(canvas, metrics, Diagonal::UpperRightToLowerLeft),
        0x1FB9A => {
            edge_triangle(metrics, canvas, Edge::Top);
            edge_triangle(metrics, canvas, Edge::Bottom);
        }
        0x1FB9B => {
            edge_triangle(metrics, canvas, Edge::Left);
            edge_triangle(metrics, canvas, Edge::Right);
        }
        0x1FB9C => corner_triangle_shade(metrics, canvas, Corner::TopLeft, Shade::MEDIUM),
        0x1FB9D => corner_triangle_shade(metrics, canvas, Corner::TopRight, Shade::MEDIUM),
        0x1FB9E => corner_triangle_shade(metrics, canvas, Corner::BottomRight, Shade::MEDIUM),
        0x1FB9F => corner_triangle_shade(metrics, canvas, Corner::BottomLeft, Shade::MEDIUM),
        0x1FBA0..=0x1FBAE => corner_diagonal_lines(metrics, canvas, corner_lines(codepoint)),
        0x1FBAF => lines_char(
            metrics,
            canvas,
            Lines {
                up: Style::Heavy,
                right: Style::Light,
                down: Style::Heavy,
                left: Style::Light,
            },
        ),
        0x1FBBD => {
            light_diagonal_cross(metrics, canvas);
            canvas.invert();
            canvas.clip_to_cells();
        }
        0x1FBBE => {
            corner_diagonal_lines(metrics, canvas, Quads::BOTTOM_RIGHT);
            canvas.invert();
            canvas.clip_to_cells();
        }
        0x1FBBF => {
            corner_diagonal_lines(metrics, canvas, Quads::ALL);
            canvas.invert();
            canvas.clip_to_cells();
        }
        0x1FBCE => block(metrics, canvas, Alignment::LEFT, TWO_THIRDS, 1.0),
        0x1FBCF => block(metrics, canvas, Alignment::LEFT, ONE_THIRD, 1.0),
        0x1FBD0..=0x1FBDF => cell_diagonals(codepoint, canvas, metrics),
        0x1FBE0..=0x1FBEF => circle_segments(codepoint, canvas, metrics),
        _ => {}
    }
}

/// The edges U+1FB68 to U+1FB6B and U+1FB6C to U+1FB6F point their triangles from, in order.
const EDGES: [Edge; 4] = [Edge::Left, Edge::Top, Edge::Right, Edge::Bottom];

/// Two-by-three blocks; the codepoints skip the patterns that other blocks already encode.
fn sextant(codepoint: u32, canvas: &mut Canvas, metrics: &CellMetrics) {
    let index = codepoint - 0x1FB00;
    let bits = index + index / 0x14 + 1;
    let columns = [
        (Fraction::ZERO, Fraction::HALF),
        (Fraction::HALF, Fraction::FULL),
    ];
    let rows = [
        (Fraction::ZERO, Fraction::ONE_THIRD),
        (Fraction::ONE_THIRD, Fraction::TWO_THIRDS),
        (Fraction::TWO_THIRDS, Fraction::FULL),
    ];
    for bit in 0..6 {
        if bits & (1 << bit) != 0 {
            fill(metrics, canvas, columns[bit % 2], rows[bit / 2]);
        }
    }
}

/// The filled region of a smooth mosaic, drawn on a three-by-four grid: `#` marks filled
/// points and `/` or `\` a diagonal edge.
fn mosaic_pattern(codepoint: u32) -> Option<[&'static str; 4]> {
    Some(match codepoint {
        0x1FB3C => ["...", "...", "#..", "##."],
        0x1FB3D => ["...", "...", "#\\.", "###"],
        0x1FB3E => ["...", "#..", "#\\.", "##."],
        0x1FB3F => ["...", "#..", "##.", "###"],
        0x1FB40 => ["#..", "#..", "##.", "##."],
        0x1FB41 => ["/##", "###", "###", "###"],
        0x1FB42 => ["./#", "###", "###", "###"],
        0x1FB43 => [".##", ".##", "###", "###"],
        0x1FB44 => ["..#", ".##", "###", "###"],
        0x1FB45 => [".##", ".##", ".##", "###"],
        0x1FB46 => ["...", "./#", "###", "###"],
        0x1FB47 => ["...", "...", "..#", ".##"],
        0x1FB48 => ["...", "...", "./#", "###"],
        0x1FB49 => ["...", "..#", "./#", ".##"],
        0x1FB4A => ["...", "..#", ".##", "###"],
        0x1FB4B => ["..#", "..#", ".##", ".##"],
        0x1FB4C => ["##\\", "###", "###", "###"],
        0x1FB4D => ["#\\.", "###", "###", "###"],
        0x1FB4E => ["##.", "##.", "###", "###"],
        0x1FB4F => ["#..", "##.", "###", "###"],
        0x1FB50 => ["##.", "##.", "##.", "###"],
        0x1FB51 => ["...", "#\\.", "###", "###"],
        0x1FB52 => ["###", "###", "###", "\\##"],
        0x1FB53 => ["###", "###", "###", ".\\#"],
        0x1FB54 => ["###", "###", ".##", ".##"],
        0x1FB55 => ["###", "###", ".##", "..#"],
        0x1FB56 => ["###", ".##", ".##", ".##"],
        0x1FB57 => ["##.", "#..", "...", "..."],
        0x1FB58 => ["###", "#/.", "...", "..."],
        0x1FB59 => ["##.", "#/.", "#..", "..."],
        0x1FB5A => ["###", "##.", "#..", "..."],
        0x1FB5B => ["##.", "##.", "#..", "#.."],
        0x1FB5C => ["###", "###", "#/.", "..."],
        0x1FB5D => ["###", "###", "###", "##/"],
        0x1FB5E => ["###", "###", "###", "#/."],
        0x1FB5F => ["###", "###", "##.", "##."],
        0x1FB60 => ["###", "###", "##.", "#.."],
        0x1FB61 => ["###", "##.", "##.", "##."],
        0x1FB62 => [".##", "..#", "...", "..."],
        0x1FB63 => ["###", ".\\#", "...", "..."],
        0x1FB64 => [".##", ".\\#", "..#", "..."],
        0x1FB65 => ["###", ".##", "..#", "..."],
        0x1FB66 => [".##", ".##", "..#", "..#"],
        0x1FB67 => ["###", "###", ".\\#", "..."],
        _ => return None,
    })
}

/// Fills the polygon through a mosaic's outline points, clockwise from the top left, skipping
/// points that lie along a straight edge between their neighbors.
fn smooth_mosaic(codepoint: u32, canvas: &mut Canvas, metrics: &CellMetrics) {
    let Some(pattern) = mosaic_pattern(codepoint) else {
        return;
    };
    let on = |row: usize, column: usize| pattern[row].as_bytes()[column] == b'#';
    let top = 0.0;
    let upper = Fraction::ONE_THIRD.float(metrics.cell_height);
    let lower = Fraction::TWO_THIRDS.float(metrics.cell_height);
    let bottom = f64::from(metrics.cell_height);
    let left = 0.0;
    let center = Fraction::HALF.float(metrics.cell_width);
    let right = f64::from(metrics.cell_width);
    let outline = [
        (on(0, 0), (left, top)),
        (on(1, 0) && (!on(0, 0) || !on(2, 0)), (left, upper)),
        (on(2, 0) && (!on(1, 0) || !on(3, 0)), (left, lower)),
        (on(3, 0), (left, bottom)),
        (on(3, 1) && (!on(3, 0) || !on(3, 2)), (center, bottom)),
        (on(3, 2), (right, bottom)),
        (on(2, 2) && (!on(3, 2) || !on(1, 2)), (right, lower)),
        (on(1, 2) && (!on(2, 2) || !on(0, 2)), (right, upper)),
        (on(0, 2), (right, top)),
        (on(0, 1) && (!on(0, 2) || !on(0, 0)), (center, top)),
    ];
    let mut path = SpritePath::default();
    for (_, (x, y)) in outline.iter().filter(|(present, _)| *present) {
        path.line_to(*x, *y);
    }
    path.close();
    canvas.fill_path(path, Shade::ON);
}

fn vertical_eighth(column: u32, canvas: &mut Canvas, metrics: &CellMetrics) {
    let column = column as usize;
    fill(
        metrics,
        canvas,
        (Fraction::EIGHTHS[column], Fraction::EIGHTHS[column + 1]),
        (Fraction::ZERO, Fraction::FULL),
    );
}

fn horizontal_eighth(row: u32, canvas: &mut Canvas, metrics: &CellMetrics) {
    let row = row as usize;
    fill(
        metrics,
        canvas,
        (Fraction::ZERO, Fraction::FULL),
        (Fraction::EIGHTHS[row], Fraction::EIGHTHS[row + 1]),
    );
}

fn blocks(codepoint: u32, canvas: &mut Canvas, metrics: &CellMetrics) {
    let upper = Alignment::UPPER;
    let lower = Alignment::LOWER;
    let left = Alignment::LEFT;
    let right = Alignment::RIGHT;
    match codepoint {
        0x1FB7C => {
            block(metrics, canvas, left, ONE_EIGHTH, 1.0);
            block(metrics, canvas, lower, 1.0, ONE_EIGHTH);
        }
        0x1FB7D => {
            block(metrics, canvas, left, ONE_EIGHTH, 1.0);
            block(metrics, canvas, upper, 1.0, ONE_EIGHTH);
        }
        0x1FB7E => {
            block(metrics, canvas, right, ONE_EIGHTH, 1.0);
            block(metrics, canvas, upper, 1.0, ONE_EIGHTH);
        }
        0x1FB7F => {
            block(metrics, canvas, right, ONE_EIGHTH, 1.0);
            block(metrics, canvas, lower, 1.0, ONE_EIGHTH);
        }
        0x1FB80 => {
            block(metrics, canvas, upper, 1.0, ONE_EIGHTH);
            block(metrics, canvas, lower, 1.0, ONE_EIGHTH);
        }
        // Rows one, three, five, and eight of eight.
        0x1FB81 => {
            for row in [0, 2, 4, 7] {
                horizontal_eighth(row, canvas, metrics);
            }
        }
        0x1FB82 => block(metrics, canvas, upper, 1.0, ONE_QUARTER),
        0x1FB83 => block(metrics, canvas, upper, 1.0, THREE_EIGHTHS),
        0x1FB84 => block(metrics, canvas, upper, 1.0, FIVE_EIGHTHS),
        0x1FB85 => block(metrics, canvas, upper, 1.0, THREE_QUARTERS),
        0x1FB86 => block(metrics, canvas, upper, 1.0, SEVEN_EIGHTHS),
        0x1FB87 => block(metrics, canvas, right, ONE_QUARTER, 1.0),
        0x1FB88 => block(metrics, canvas, right, THREE_EIGHTHS, 1.0),
        0x1FB89 => block(metrics, canvas, right, FIVE_EIGHTHS, 1.0),
        0x1FB8A => block(metrics, canvas, right, THREE_QUARTERS, 1.0),
        0x1FB8B => block(metrics, canvas, right, SEVEN_EIGHTHS, 1.0),
        0x1FB8C => block_shade(metrics, canvas, left, (HALF, 1.0), Shade::MEDIUM),
        0x1FB8D => block_shade(metrics, canvas, right, (HALF, 1.0), Shade::MEDIUM),
        0x1FB8E => block_shade(metrics, canvas, upper, (1.0, HALF), Shade::MEDIUM),
        0x1FB8F => block_shade(metrics, canvas, lower, (1.0, HALF), Shade::MEDIUM),
        0x1FB90 => full_block_shade(metrics, canvas, Shade::MEDIUM),
        0x1FB91 => {
            full_block_shade(metrics, canvas, Shade::MEDIUM);
            block(metrics, canvas, upper, 1.0, HALF);
        }
        0x1FB92 => {
            full_block_shade(metrics, canvas, Shade::MEDIUM);
            block(metrics, canvas, lower, 1.0, HALF);
        }
        0x1FB94 => {
            full_block_shade(metrics, canvas, Shade::MEDIUM);
            block(metrics, canvas, right, HALF, 1.0);
        }
        0x1FB95 => checkerboard(metrics, canvas, 0),
        0x1FB96 => checkerboard(metrics, canvas, 1),
        0x1FB97 => {
            let width = signed(canvas.width());
            let height = canvas.height();
            canvas.fill_box(
                0,
                signed(height / 4),
                width,
                signed(2 * height / 4),
                Shade::ON,
            );
            canvas.fill_box(0, signed(3 * height / 4), width, signed(height), Shade::ON);
        }
        // U+1FB93 is unassigned and draws nothing.
        _ => {}
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Diagonal {
    UpperLeftToLowerRight,
    UpperRightToLowerLeft,
}

/// Parallel diagonal lines filling the cell.
fn diagonal_fill(canvas: &mut Canvas, metrics: &CellMetrics, direction: Diagonal) {
    canvas.clip_to_cells();
    let thick_px = Thickness::Light.pixels(metrics.box_thickness);
    let line_count = metrics.cell_width / thick_px.saturating_mul(2).max(1);
    let width = f64::from(metrics.cell_width);
    let height = f64::from(metrics.cell_height);
    let thick = f64::from(thick_px);
    let stride = (width / f64::from(line_count)).round();
    let line_count = signed(line_count);
    for line in -line_count..=line_count {
        let near = f64::from(line) * stride;
        let far = width + near;
        let (top, bottom) = match direction {
            Diagonal::UpperLeftToLowerRight => (near, far),
            Diagonal::UpperRightToLowerLeft => (far, near),
        };
        canvas.line((top, 0.0), (bottom, height), thick);
    }
}

/// A triangle from the cell's center to the edge `to`.
fn edge_triangle(metrics: &CellMetrics, canvas: &mut Canvas, to: Edge) {
    let upper = 0.0;
    let middle = (f64::from(metrics.cell_height) / 2.0).round();
    let lower = f64::from(metrics.cell_height);
    let left = 0.0;
    let center = (f64::from(metrics.cell_width) / 2.0).round();
    let right = f64::from(metrics.cell_width);
    let (start, end) = match to {
        Edge::Top => ((right, upper), (left, upper)),
        Edge::Left => ((left, upper), (left, lower)),
        Edge::Bottom => ((left, lower), (right, lower)),
        Edge::Right => ((right, lower), (right, upper)),
    };
    canvas.triangle([(center, middle), start, end], Shade::ON);
}

/// The corners U+1FBA0 to U+1FBAE join with diagonal lines, in codepoint order.
fn corner_lines(codepoint: u32) -> Quads {
    const TOP_LEFT: Quads = Quads::TOP_LEFT;
    const TOP_RIGHT: Quads = Quads::TOP_RIGHT;
    const BOTTOM_LEFT: Quads = Quads::BOTTOM_LEFT;
    const BOTTOM_RIGHT: Quads = Quads::BOTTOM_RIGHT;
    match codepoint {
        0x1FBA0 => TOP_LEFT,
        0x1FBA1 => TOP_RIGHT,
        0x1FBA2 => BOTTOM_LEFT,
        0x1FBA3 => BOTTOM_RIGHT,
        0x1FBA4 => TOP_LEFT | BOTTOM_LEFT,
        0x1FBA5 => TOP_RIGHT | BOTTOM_RIGHT,
        0x1FBA6 => BOTTOM_LEFT | BOTTOM_RIGHT,
        0x1FBA7 => TOP_LEFT | TOP_RIGHT,
        0x1FBA8 => TOP_LEFT | BOTTOM_RIGHT,
        0x1FBA9 => TOP_RIGHT | BOTTOM_LEFT,
        0x1FBAA => TOP_RIGHT | BOTTOM_LEFT | BOTTOM_RIGHT,
        0x1FBAB => TOP_LEFT | BOTTOM_LEFT | BOTTOM_RIGHT,
        0x1FBAC => TOP_LEFT | TOP_RIGHT | BOTTOM_RIGHT,
        0x1FBAD => TOP_LEFT | TOP_RIGHT | BOTTOM_LEFT,
        _ => Quads::ALL,
    }
}

/// Diagonal lines cutting off the chosen corners, between the middles of the edges.
fn corner_diagonal_lines(metrics: &CellMetrics, canvas: &mut Canvas, corners: Quads) {
    let thick = f64::from(Thickness::Light.pixels(metrics.box_thickness));
    let width = f64::from(metrics.cell_width);
    let height = f64::from(metrics.cell_height);
    let center_x = f64::from(metrics.cell_width.div_ceil(2));
    let center_y = f64::from(metrics.cell_height.div_ceil(2));
    for (corner, edge) in [
        (Quads::TOP_LEFT, (0.0, 0.0)),
        (Quads::TOP_RIGHT, (width, 0.0)),
        (Quads::BOTTOM_LEFT, (0.0, height)),
        (Quads::BOTTOM_RIGHT, (width, height)),
    ] {
        if corners.contains(corner) {
            canvas.line((center_x, edge.1), (edge.0, center_y), thick);
        }
    }
}

fn cell_diagonal(metrics: &CellMetrics, canvas: &mut Canvas, from: Alignment, to: Alignment) {
    let width = f64::from(metrics.cell_width);
    let height = f64::from(metrics.cell_height);
    canvas.line(
        from.point(width, height),
        to.point(width, height),
        f64::from(Thickness::Light.pixels(metrics.box_thickness)),
    );
}

fn cell_diagonals(codepoint: u32, canvas: &mut Canvas, metrics: &CellMetrics) {
    let upper_left = Alignment::UPPER_LEFT;
    let upper_center = Alignment::UPPER;
    let upper_right = Alignment::UPPER_RIGHT;
    let middle_left = Alignment::LEFT;
    let middle_center = Alignment::CENTER;
    let middle_right = Alignment::RIGHT;
    let lower_left = Alignment::LOWER_LEFT;
    let lower_center = Alignment::LOWER;
    let lower_right = Alignment::LOWER_RIGHT;
    let segments: &[(Alignment, Alignment)] = match codepoint {
        0x1FBD0 => &[(middle_right, lower_left)],
        0x1FBD1 => &[(upper_right, middle_left)],
        0x1FBD2 => &[(upper_left, middle_right)],
        0x1FBD3 => &[(middle_left, lower_right)],
        0x1FBD4 => &[(upper_left, lower_center)],
        0x1FBD5 => &[(upper_center, lower_right)],
        0x1FBD6 => &[(upper_right, lower_center)],
        0x1FBD7 => &[(upper_center, lower_left)],
        0x1FBD8 => &[(upper_left, middle_center), (middle_center, upper_right)],
        0x1FBD9 => &[(upper_right, middle_center), (middle_center, lower_right)],
        0x1FBDA => &[(lower_left, middle_center), (middle_center, lower_right)],
        0x1FBDB => &[(upper_left, middle_center), (middle_center, lower_left)],
        0x1FBDC => &[(upper_left, lower_center), (lower_center, upper_right)],
        0x1FBDD => &[(upper_right, middle_left), (middle_left, lower_right)],
        0x1FBDE => &[(lower_left, upper_center), (upper_center, lower_right)],
        0x1FBDF => &[(upper_left, middle_right), (middle_right, lower_left)],
        _ => &[],
    };
    for (from, to) in segments {
        cell_diagonal(metrics, canvas, *from, *to);
    }
}

fn circle_segments(codepoint: u32, canvas: &mut Canvas, metrics: &CellMetrics) {
    match codepoint {
        0x1FBE0 => circle(metrics, canvas, Alignment::UPPER, false),
        0x1FBE1 => circle(metrics, canvas, Alignment::RIGHT, false),
        0x1FBE2 => circle(metrics, canvas, Alignment::LOWER, false),
        0x1FBE3 => circle(metrics, canvas, Alignment::LEFT, false),
        0x1FBE4 => block(metrics, canvas, Alignment::UPPER, 0.5, 0.5),
        0x1FBE5 => block(metrics, canvas, Alignment::LOWER, 0.5, 0.5),
        0x1FBE6 => block(metrics, canvas, Alignment::LEFT, 0.5, 0.5),
        0x1FBE7 => block(metrics, canvas, Alignment::RIGHT, 0.5, 0.5),
        0x1FBE8 => circle(metrics, canvas, Alignment::UPPER, true),
        0x1FBE9 => circle(metrics, canvas, Alignment::RIGHT, true),
        0x1FBEA => circle(metrics, canvas, Alignment::LOWER, true),
        0x1FBEB => circle(metrics, canvas, Alignment::LEFT, true),
        0x1FBEC => circle(metrics, canvas, Alignment::UPPER_RIGHT, true),
        0x1FBED => circle(metrics, canvas, Alignment::LOWER_LEFT, true),
        0x1FBEE => circle(metrics, canvas, Alignment::LOWER_RIGHT, true),
        0x1FBEF => circle(metrics, canvas, Alignment::UPPER_LEFT, true),
        _ => {}
    }
}

fn checkerboard(metrics: &CellMetrics, canvas: &mut Canvas, parity: u32) {
    let columns = 4;
    let rows =
        whole((4.0 * (f64::from(metrics.cell_height) / f64::from(metrics.cell_width))).round());
    let rows = u32::try_from(rows).unwrap_or(0);
    for column in 0..columns {
        let x0 = metrics.cell_width * column / columns;
        let x1 = metrics.cell_width * (column + 1) / columns;
        for row in 0..rows {
            let y0 = metrics.cell_height * row / rows;
            let y1 = metrics.cell_height * (row + 1) / rows;
            if (column + row) % 2 == parity {
                canvas.fill_rect(
                    signed(x0),
                    signed(y0),
                    signed(x1.saturating_sub(x0)),
                    signed(y1.saturating_sub(y0)),
                    Shade::ON,
                );
            }
        }
    }
}

/// A circle as wide as the cell's shorter side, centered at `position` and clipped to the cell.
pub(super) fn circle(
    metrics: &CellMetrics,
    canvas: &mut Canvas,
    position: Alignment,
    filled: bool,
) {
    canvas.clip_to_cells();
    let width = f64::from(metrics.cell_width);
    let height = f64::from(metrics.cell_height);
    let (x, y) = position.point(width, height);
    let radius = 0.5 * width.min(height);
    let thick = f64::from(Thickness::Light.pixels(metrics.box_thickness));
    let mut path = SpritePath::default();
    if filled {
        path.circle(x, y, radius);
        canvas.fill_path(path, Shade::ON);
    } else {
        path.circle(x, y, radius - thick / 2.0);
        canvas.stroke_path(path, thick, LineCap::Butt);
    }
}
