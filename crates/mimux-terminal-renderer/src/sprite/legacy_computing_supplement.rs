//! The Symbols for Legacy Computing Supplement characters Ghostty draws, between U+1CC1B and
//! U+1CEAF: box pieces, separated quadrants and sextants, circle pieces, octants, and sixteenth
//! blocks.
//!
//! Ported from Ghostty 1.4.0's `src/font/sprite/draw/symbols_for_legacy_computing_supplement.zig`
//! (see `LICENSE-GHOSTTY`).

use std::f64::consts::SQRT_2;

use tiny_skia::LineCap;

use super::{
    box_drawing::{Lines, Style, lines_char},
    canvas::{Canvas, Shade, SpritePath, signed},
    geometry::{Alignment, Corner, Fraction, fill},
    legacy_computing::circle,
};
use crate::metrics::CellMetrics;

/// The filled octants of U+1CD00 to U+1CDE5, bit `n - 1` for octant `n`, numbered left to right
/// and top to bottom, from Ghostty's `octants.txt`.
const OCTANTS: [u8; 230] = [
    0x04, 0x06, 0x07, 0x08, 0x09, 0x0B, 0x0C, 0x0D, 0x0E, 0x10, 0x11, 0x12, 0x13, 0x15, 0x16, 0x17,
    0x18, 0x19, 0x1A, 0x1B, 0x1C, 0x1D, 0x1E, 0x1F, 0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27,
    0x29, 0x2A, 0x2B, 0x2C, 0x2D, 0x2E, 0x2F, 0x30, 0x31, 0x32, 0x33, 0x34, 0x35, 0x36, 0x37, 0x38,
    0x39, 0x3A, 0x3B, 0x3C, 0x3D, 0x3E, 0x41, 0x42, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49, 0x4A,
    0x4B, 0x4C, 0x4D, 0x4E, 0x4F, 0x51, 0x52, 0x53, 0x54, 0x56, 0x57, 0x58, 0x59, 0x5B, 0x5C, 0x5D,
    0x5E, 0x60, 0x61, 0x62, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69, 0x6A, 0x6B, 0x6C, 0x6D, 0x6E,
    0x6F, 0x70, 0x71, 0x72, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7A, 0x7B, 0x7C, 0x7D, 0x7E,
    0x7F, 0x81, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8A, 0x8B, 0x8C, 0x8D, 0x8E, 0x8F,
    0x90, 0x91, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9A, 0x9B, 0x9C, 0x9D, 0x9E, 0x9F,
    0xA1, 0xA2, 0xA3, 0xA4, 0xA6, 0xA7, 0xA8, 0xA9, 0xAB, 0xAC, 0xAD, 0xAE, 0xB0, 0xB1, 0xB2, 0xB3,
    0xB4, 0xB5, 0xB6, 0xB7, 0xB8, 0xB9, 0xBA, 0xBB, 0xBC, 0xBD, 0xBE, 0xBF, 0xC1, 0xC2, 0xC3, 0xC4,
    0xC5, 0xC6, 0xC7, 0xC8, 0xC9, 0xCA, 0xCB, 0xCC, 0xCD, 0xCE, 0xCF, 0xD0, 0xD1, 0xD2, 0xD3, 0xD4,
    0xD5, 0xD6, 0xD7, 0xD8, 0xD9, 0xDA, 0xDB, 0xDC, 0xDD, 0xDE, 0xDF, 0xE0, 0xE1, 0xE2, 0xE3, 0xE4,
    0xE5, 0xE6, 0xE7, 0xE8, 0xE9, 0xEA, 0xEB, 0xEC, 0xED, 0xEE, 0xEF, 0xF1, 0xF2, 0xF3, 0xF4, 0xF6,
    0xF7, 0xF8, 0xF9, 0xFB, 0xFD, 0xFE,
];

/// Control point distance, as a fraction of the radius, of a cubic approximating a quarter circle.
const ARC_CONTROL: f64 = (SQRT_2 - 1.0) * 4.0 / 3.0;

pub(super) fn draw(codepoint: u32, canvas: &mut Canvas, metrics: &CellMetrics) {
    match codepoint {
        0x1CC1B..=0x1CC1E => box_pieces(codepoint, canvas, metrics),
        0x1CC21..=0x1CC2F => separated_quadrants(codepoint - 0x1CC20, canvas),
        0x1CC30..=0x1CC3F => circle_pieces(codepoint, canvas, metrics),
        0x1CD00..=0x1CDE5 => octant(codepoint, canvas, metrics),
        0x1CE00 => {
            circle(metrics, canvas, Alignment::LEFT, false);
            circle(metrics, canvas, Alignment::RIGHT, false);
        }
        0x1CE01 => {
            circle(metrics, canvas, Alignment::UPPER, false);
            circle(metrics, canvas, Alignment::LOWER, false);
        }
        0x1CE0B => {
            circle_piece(canvas, metrics, (0.0, 0.0), (1.0, 0.5), Corner::TopLeft);
            circle_piece(canvas, metrics, (0.0, 0.0), (1.0, 0.5), Corner::BottomLeft);
        }
        0x1CE0C => {
            circle_piece(canvas, metrics, (1.0, 0.0), (1.0, 0.5), Corner::TopRight);
            circle_piece(canvas, metrics, (1.0, 0.0), (1.0, 0.5), Corner::BottomRight);
        }
        0x1CE16..=0x1CE19 => vertical_box_pieces(codepoint, canvas, metrics),
        0x1CE51..=0x1CE8F => separated_sextants(codepoint - 0x1CE50, canvas),
        0x1CE90..=0x1CEAF => sixteenths(codepoint, canvas, metrics),
        _ => {}
    }
}

fn box_pieces(codepoint: u32, canvas: &mut Canvas, metrics: &CellMetrics) {
    let width = signed(canvas.width());
    let height = signed(canvas.height());
    let thick = signed(metrics.box_thickness);
    let horizontal = Lines {
        left: Style::Light,
        right: Style::Light,
        ..Lines::default()
    };
    match codepoint {
        0x1CC1B => {
            lines_char(metrics, canvas, horizontal);
            canvas.fill_box(width - thick, 0, width, height.div_euclid(2), Shade::ON);
        }
        0x1CC1C => {
            lines_char(metrics, canvas, horizontal);
            canvas.fill_box(
                width - thick,
                height.div_euclid(2),
                width,
                height,
                Shade::ON,
            );
        }
        0x1CC1D => {
            canvas.fill_box(0, 0, width, thick, Shade::ON);
            canvas.fill_box(0, 0, thick, height.div_euclid(2), Shade::ON);
        }
        0x1CC1E => {
            canvas.fill_box(0, height - thick, width, height, Shade::ON);
            canvas.fill_box(0, height.div_euclid(2), thick, height, Shade::ON);
        }
        _ => {}
    }
}

fn vertical_box_pieces(codepoint: u32, canvas: &mut Canvas, metrics: &CellMetrics) {
    let width = signed(canvas.width());
    let height = signed(canvas.height());
    let thick = signed(metrics.box_thickness);
    let vertical = Lines {
        up: Style::Light,
        down: Style::Light,
        ..Lines::default()
    };
    lines_char(metrics, canvas, vertical);
    let half = width.div_euclid(2);
    match codepoint {
        0x1CE16 => canvas.fill_box(half, 0, width, thick, Shade::ON),
        0x1CE17 => canvas.fill_box(half, height - thick, width, height, Shade::ON),
        0x1CE18 => canvas.fill_box(0, 0, half, thick, Shade::ON),
        0x1CE19 => canvas.fill_box(0, height - thick, half, height, Shade::ON),
        _ => {}
    }
}

/// Quadrants with gaps between them and around the cell, bit 0 top left to bit 3 bottom right.
fn separated_quadrants(bits: u32, canvas: &mut Canvas) {
    let width = signed(canvas.width());
    let height = signed(canvas.height());
    let gap = (width / 12).max(1);
    let middle_gap_x = gap * 2 + width % 2;
    let middle_gap_y = gap * 2 + height % 2;
    let block_width = (width - gap * 2 - middle_gap_x) / 2;
    let block_height = (height - gap * 2 - middle_gap_y) / 2;
    let columns = [gap, gap + block_width + middle_gap_x];
    let rows = [gap, gap + block_height + middle_gap_y];
    for bit in 0..4 {
        if bits & (1 << bit) != 0 {
            let (x, y) = (columns[bit % 2], rows[bit / 2]);
            canvas.fill_box(x, y, x + block_width, y + block_height, Shade::ON);
        }
    }
}

/// Sextants with gaps between them and around the cell, bit 0 top left to bit 5 bottom right;
/// the middle row takes leftover height.
fn separated_sextants(bits: u32, canvas: &mut Canvas) {
    let width = signed(canvas.width());
    let height = signed(canvas.height());
    let gap = (width / 12).max(1);
    let middle_gap_x = gap * 2 + width % 2;
    let middle_gap_y = gap * 2 + (height % 3).div_euclid(2);
    let block_width = (width - gap * 2 - middle_gap_x) / 2;
    let block_height = (height - gap * 2 - middle_gap_y * 2).div_euclid(3);
    let middle_height = height - gap * 2 - middle_gap_y * 2 - block_height * 2;
    let columns = [gap, gap + block_width + middle_gap_x];
    let middle_top = gap + block_height + middle_gap_y;
    let rows = [
        (gap, block_height),
        (middle_top, middle_height),
        (middle_top + middle_height + middle_gap_y, block_height),
    ];
    for bit in 0..6 {
        if bits & (1 << bit) != 0 {
            let x = columns[bit % 2];
            let (y, row_height) = rows[bit / 2];
            canvas.fill_box(x, y, x + block_width, y + row_height, Shade::ON);
        }
    }
}

fn octant(codepoint: u32, canvas: &mut Canvas, metrics: &CellMetrics) {
    let Some(octants) = OCTANTS.get((codepoint - 0x1CD00) as usize) else {
        return;
    };
    let columns = [
        (Fraction::ZERO, Fraction::HALF),
        (Fraction::HALF, Fraction::FULL),
    ];
    let quarters = Fraction::QUARTERS;
    for bit in 0..8 {
        if octants & (1 << bit) != 0 {
            let row = bit / 2;
            fill(
                metrics,
                canvas,
                columns[bit % 2],
                (quarters[row], quarters[row + 1]),
            );
        }
    }
}

fn sixteenths(codepoint: u32, canvas: &mut Canvas, metrics: &CellMetrics) {
    let q = Fraction::QUARTERS;
    let (columns, rows) = match codepoint {
        0x1CE90..=0x1CE9F => {
            let index = (codepoint - 0x1CE90) as usize;
            let (column, row) = (index % 4, index / 4);
            ((q[column], q[column + 1]), (q[row], q[row + 1]))
        }
        0x1CEA0 => ((q[2], q[4]), (q[3], q[4])),
        0x1CEA1 => ((q[1], q[4]), (q[3], q[4])),
        0x1CEA2 => ((q[0], q[3]), (q[3], q[4])),
        0x1CEA3 => ((q[0], q[2]), (q[3], q[4])),
        0x1CEA4 => ((q[0], q[1]), (q[2], q[4])),
        0x1CEA5 => ((q[0], q[1]), (q[1], q[4])),
        0x1CEA6 => ((q[0], q[1]), (q[0], q[3])),
        0x1CEA7 => ((q[0], q[1]), (q[0], q[2])),
        0x1CEA8 => ((q[0], q[2]), (q[0], q[1])),
        0x1CEA9 => ((q[0], q[3]), (q[0], q[1])),
        0x1CEAA => ((q[1], q[4]), (q[0], q[1])),
        0x1CEAB => ((q[2], q[4]), (q[0], q[1])),
        0x1CEAC => ((q[3], q[4]), (q[0], q[2])),
        0x1CEAD => ((q[3], q[4]), (q[0], q[3])),
        0x1CEAE => ((q[3], q[4]), (q[1], q[4])),
        0x1CEAF => ((q[3], q[4]), (q[2], q[4])),
        _ => return,
    };
    fill(metrics, canvas, columns, rows);
}

/// Twelfth and quarter circles: each piece is the part of one ellipse inside its cell.
fn circle_pieces(codepoint: u32, canvas: &mut Canvas, metrics: &CellMetrics) {
    let (cell, size, corner) = match codepoint {
        0x1CC30 => ((0.0, 0.0), (2.0, 2.0), Corner::TopLeft),
        0x1CC31 => ((1.0, 0.0), (2.0, 2.0), Corner::TopLeft),
        0x1CC32 => ((2.0, 0.0), (2.0, 2.0), Corner::TopRight),
        0x1CC33 => ((3.0, 0.0), (2.0, 2.0), Corner::TopRight),
        0x1CC34 => ((0.0, 1.0), (2.0, 2.0), Corner::TopLeft),
        0x1CC35 => ((0.0, 0.0), (1.0, 1.0), Corner::TopLeft),
        0x1CC36 => ((1.0, 0.0), (1.0, 1.0), Corner::TopRight),
        0x1CC37 => ((3.0, 1.0), (2.0, 2.0), Corner::TopRight),
        0x1CC38 => ((0.0, 2.0), (2.0, 2.0), Corner::BottomLeft),
        0x1CC39 => ((0.0, 1.0), (1.0, 1.0), Corner::BottomLeft),
        0x1CC3A => ((1.0, 1.0), (1.0, 1.0), Corner::BottomRight),
        0x1CC3B => ((3.0, 2.0), (2.0, 2.0), Corner::BottomRight),
        0x1CC3C => ((0.0, 3.0), (2.0, 2.0), Corner::BottomLeft),
        0x1CC3D => ((1.0, 3.0), (2.0, 2.0), Corner::BottomLeft),
        0x1CC3E => ((2.0, 3.0), (2.0, 2.0), Corner::BottomRight),
        0x1CC3F => ((3.0, 3.0), (2.0, 2.0), Corner::BottomRight),
        _ => return,
    };
    circle_piece(canvas, metrics, cell, size, corner);
}

/// Strokes the quarter of an ellipse with radii `size` cells at `corner`, for the cell at
/// `cell` in the group of cells the ellipse spans, clipped to that cell.
fn circle_piece(
    canvas: &mut Canvas,
    metrics: &CellMetrics,
    (cell_x, cell_y): (f64, f64),
    (size_x, size_y): (f64, f64),
    corner: Corner,
) {
    let cell_width = f64::from(canvas.width());
    let cell_height = f64::from(canvas.height());
    let radius_x = cell_width * size_x;
    let radius_y = cell_height * size_y;
    let x = cell_width * cell_x;
    let y = cell_height * cell_y;
    canvas.clip_to_cells();

    let control_x = ARC_CONTROL * radius_x;
    let control_y = ARC_CONTROL * radius_y;
    let thick = f64::from(metrics.box_thickness);
    let half = thick * 0.5;

    let mut path = SpritePath::default();
    match corner {
        Corner::TopLeft => {
            path.move_to(radius_x - x, half - y);
            path.curve_to(
                radius_x - control_x - x,
                half - y,
                half - x,
                radius_y - control_y - y,
                half - x,
                radius_y - y,
            );
        }
        Corner::TopRight => {
            path.move_to(radius_x - x, half - y);
            path.curve_to(
                radius_x + control_x - x,
                half - y,
                radius_x * 2.0 - half - x,
                radius_y - control_y - y,
                radius_x * 2.0 - half - x,
                radius_y - y,
            );
        }
        Corner::BottomLeft => {
            path.move_to(half - x, radius_y - y);
            path.curve_to(
                half - x,
                radius_y + control_y - y,
                radius_x - control_x - x,
                radius_y * 2.0 - half - y,
                radius_x - x,
                radius_y * 2.0 - half - y,
            );
        }
        Corner::BottomRight => {
            path.move_to(radius_x * 2.0 - half - x, radius_y - y);
            path.curve_to(
                radius_x * 2.0 - half - x,
                radius_y + control_y - y,
                radius_x + control_x - x,
                radius_y * 2.0 - half - y,
                radius_x - x,
                radius_y * 2.0 - half - y,
            );
        }
    }
    canvas.stroke_path(path, thick, LineCap::Butt);
}
