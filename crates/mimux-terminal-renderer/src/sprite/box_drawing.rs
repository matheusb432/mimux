//! Box Drawing, U+2500 to U+257F.
//!
//! Ported from Ghostty 1.3.1's `src/font/sprite/draw/box.zig` (see `LICENSE-GHOSTTY`).

use tiny_skia::LineCap;

use super::{
    canvas::{Canvas, Shade, SpritePath, signed},
    geometry::{Corner, Thickness, hline, hline_middle, vline, vline_middle},
};
use crate::metrics::CellMetrics;

/// The line from each edge to the center of an intersection-style character.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct Lines {
    pub(super) up: Style,
    pub(super) right: Style,
    pub(super) down: Style,
    pub(super) left: Style,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum Style {
    #[default]
    None,
    Light,
    Heavy,
    Double,
}

const fn lines(up: Style, right: Style, down: Style, left: Style) -> Lines {
    Lines {
        up,
        right,
        down,
        left,
    }
}

#[allow(
    clippy::too_many_lines,
    reason = "one arm per codepoint of the block, as in Ghostty's table"
)]
pub(super) fn draw(codepoint: u32, canvas: &mut Canvas, metrics: &CellMetrics) {
    const N: Style = Style::None;
    const L: Style = Style::Light;
    const H: Style = Style::Heavy;
    const D: Style = Style::Double;

    let light = Thickness::Light.pixels(metrics.box_thickness);
    let heavy = Thickness::Heavy.pixels(metrics.box_thickness);
    let gap = light.max(4);
    let character = match codepoint {
        0x2500 => lines(N, L, N, L),
        0x2501 => lines(N, H, N, H),
        0x2502 => lines(L, N, L, N),
        0x2503 => lines(H, N, H, N),
        0x2504 => return dash_horizontal(metrics, canvas, 3, light, gap),
        0x2505 => return dash_horizontal(metrics, canvas, 3, heavy, gap),
        0x2506 => return dash_vertical(metrics, canvas, 3, light, gap),
        0x2507 => return dash_vertical(metrics, canvas, 3, heavy, gap),
        0x2508 => return dash_horizontal(metrics, canvas, 4, light, gap),
        0x2509 => return dash_horizontal(metrics, canvas, 4, heavy, gap),
        0x250A => return dash_vertical(metrics, canvas, 4, light, gap),
        0x250B => return dash_vertical(metrics, canvas, 4, heavy, gap),
        0x250C => lines(N, L, L, N),
        0x250D => lines(N, H, L, N),
        0x250E => lines(N, L, H, N),
        0x250F => lines(N, H, H, N),
        0x2510 => lines(N, N, L, L),
        0x2511 => lines(N, N, L, H),
        0x2512 => lines(N, N, H, L),
        0x2513 => lines(N, N, H, H),
        0x2514 => lines(L, L, N, N),
        0x2515 => lines(L, H, N, N),
        0x2516 => lines(H, L, N, N),
        0x2517 => lines(H, H, N, N),
        0x2518 => lines(L, N, N, L),
        0x2519 => lines(L, N, N, H),
        0x251A => lines(H, N, N, L),
        0x251B => lines(H, N, N, H),
        0x251C => lines(L, L, L, N),
        0x251D => lines(L, H, L, N),
        0x251E => lines(H, L, L, N),
        0x251F => lines(L, L, H, N),
        0x2520 => lines(H, L, H, N),
        0x2521 => lines(H, H, L, N),
        0x2522 => lines(L, H, H, N),
        0x2523 => lines(H, H, H, N),
        0x2524 => lines(L, N, L, L),
        0x2525 => lines(L, N, L, H),
        0x2526 => lines(H, N, L, L),
        0x2527 => lines(L, N, H, L),
        0x2528 => lines(H, N, H, L),
        0x2529 => lines(H, N, L, H),
        0x252A => lines(L, N, H, H),
        0x252B => lines(H, N, H, H),
        0x252C => lines(N, L, L, L),
        0x252D => lines(N, L, L, H),
        0x252E => lines(N, H, L, L),
        0x252F => lines(N, H, L, H),
        0x2530 => lines(N, L, H, L),
        0x2531 => lines(N, L, H, H),
        0x2532 => lines(N, H, H, L),
        0x2533 => lines(N, H, H, H),
        0x2534 => lines(L, L, N, L),
        0x2535 => lines(L, L, N, H),
        0x2536 => lines(L, H, N, L),
        0x2537 => lines(L, H, N, H),
        0x2538 => lines(H, L, N, L),
        0x2539 => lines(H, L, N, H),
        0x253A => lines(H, H, N, L),
        0x253B => lines(H, H, N, H),
        0x253C => lines(L, L, L, L),
        0x253D => lines(L, L, L, H),
        0x253E => lines(L, H, L, L),
        0x253F => lines(L, H, L, H),
        0x2540 => lines(H, L, L, L),
        0x2541 => lines(L, L, H, L),
        0x2542 => lines(H, L, H, L),
        0x2543 => lines(H, L, L, H),
        0x2544 => lines(H, H, L, L),
        0x2545 => lines(L, L, H, H),
        0x2546 => lines(L, H, H, L),
        0x2547 => lines(H, H, L, H),
        0x2548 => lines(L, H, H, H),
        0x2549 => lines(H, L, H, H),
        0x254A => lines(H, H, H, L),
        0x254B => lines(H, H, H, H),
        0x254C => return dash_horizontal(metrics, canvas, 2, light, light),
        0x254D => return dash_horizontal(metrics, canvas, 2, heavy, heavy),
        0x254E => return dash_vertical(metrics, canvas, 2, light, heavy),
        0x254F => return dash_vertical(metrics, canvas, 2, heavy, heavy),
        0x2550 => lines(N, D, N, D),
        0x2551 => lines(D, N, D, N),
        0x2552 => lines(N, D, L, N),
        0x2553 => lines(N, L, D, N),
        0x2554 => lines(N, D, D, N),
        0x2555 => lines(N, N, L, D),
        0x2556 => lines(N, N, D, L),
        0x2557 => lines(N, N, D, D),
        0x2558 => lines(L, D, N, N),
        0x2559 => lines(D, L, N, N),
        0x255A => lines(D, D, N, N),
        0x255B => lines(L, N, N, D),
        0x255C => lines(D, N, N, L),
        0x255D => lines(D, N, N, D),
        0x255E => lines(L, D, L, N),
        0x255F => lines(D, L, D, N),
        0x2560 => lines(D, D, D, N),
        0x2561 => lines(L, N, L, D),
        0x2562 => lines(D, N, D, L),
        0x2563 => lines(D, N, D, D),
        0x2564 => lines(N, D, L, D),
        0x2565 => lines(N, L, D, L),
        0x2566 => lines(N, D, D, D),
        0x2567 => lines(L, D, N, D),
        0x2568 => lines(D, L, N, L),
        0x2569 => lines(D, D, N, D),
        0x256A => lines(L, D, L, D),
        0x256B => lines(D, L, D, L),
        0x256C => lines(D, D, D, D),
        0x256D => return arc(metrics, canvas, Corner::BottomRight, Thickness::Light),
        0x256E => return arc(metrics, canvas, Corner::BottomLeft, Thickness::Light),
        0x256F => return arc(metrics, canvas, Corner::TopLeft, Thickness::Light),
        0x2570 => return arc(metrics, canvas, Corner::TopRight, Thickness::Light),
        0x2571 => return light_diagonal_upper_right_to_lower_left(metrics, canvas),
        0x2572 => return light_diagonal_upper_left_to_lower_right(metrics, canvas),
        0x2573 => return light_diagonal_cross(metrics, canvas),
        0x2574 => lines(N, N, N, L),
        0x2575 => lines(L, N, N, N),
        0x2576 => lines(N, L, N, N),
        0x2577 => lines(N, N, L, N),
        0x2578 => lines(N, N, N, H),
        0x2579 => lines(H, N, N, N),
        0x257A => lines(N, H, N, N),
        0x257B => lines(N, N, H, N),
        0x257C => lines(N, H, N, L),
        0x257D => lines(L, N, H, N),
        0x257E => lines(N, L, N, H),
        0x257F => lines(H, N, L, N),
        _ => return,
    };
    lines_char(metrics, canvas, character);
}

/// The pixel ranges across the cell of light, heavy, and doubled strokes centered in it.
struct Bands {
    light: (u32, u32),
    heavy: (u32, u32),
    double: (u32, u32),
}

impl Bands {
    fn new(size: u32, light: u32, heavy: u32) -> Self {
        let light_start = size.saturating_sub(light) / 2;
        let light_end = light_start.saturating_add(light);
        let heavy_start = size.saturating_sub(heavy) / 2;
        Self {
            light: (light_start, light_end),
            heavy: (heavy_start, heavy_start.saturating_add(heavy)),
            double: (
                light_start.saturating_sub(light),
                light_end.saturating_add(light),
            ),
        }
    }

    /// Where the lines crossing this band stop, coming from the near and from the far edge,
    /// given the styles of the band's own two lines and of the two crossing lines.
    fn stops(&self, own: (Style, Style), crossing: (Style, Style)) -> (u32, u32) {
        let either = |style| own.0 == style || own.1 == style;
        if either(Style::Heavy) {
            (self.heavy.1, self.heavy.0)
        } else if own.0 != own.1 || crossing.0 == crossing.1 {
            if either(Style::Double) {
                (self.double.1, self.double.0)
            } else {
                (self.light.1, self.light.0)
            }
        } else if own == (Style::None, Style::None) {
            (self.light.1, self.light.0)
        } else {
            (self.light.0, self.light.1)
        }
    }
}

/// A stroke's pixel ranges across and along its line.
type Stroke = ((u32, u32), (u32, u32));

/// The strokes of one edge's line: one band, or two for a doubled line, each with its own
/// extent along the line.
fn edge_strokes(
    style: Style,
    across: &Bands,
    along: (u32, u32),
    double_along: [(u32, u32); 2],
) -> [Option<Stroke>; 2] {
    match style {
        Style::None => [None, None],
        Style::Light => [Some((across.light, along)), None],
        Style::Heavy => [Some((across.heavy, along)), None],
        Style::Double => [
            Some(((across.double.0, across.light.0), double_along[0])),
            Some(((across.light.1, across.double.1), double_along[1])),
        ],
    }
}

/// Draws each edge's line to the center, joining them as their styles require.
pub(super) fn lines_char(metrics: &CellMetrics, canvas: &mut Canvas, lines: Lines) {
    let light = Thickness::Light.pixels(metrics.box_thickness);
    let heavy = Thickness::Heavy.pixels(metrics.box_thickness);
    let (width, height) = (metrics.cell_width, metrics.cell_height);
    let rows = Bands::new(height, light, heavy);
    let columns = Bands::new(width, light, heavy);
    let (up_bottom, down_top) = rows.stops((lines.left, lines.right), (lines.up, lines.down));
    let (left_right, right_left) = columns.stops((lines.up, lines.down), (lines.left, lines.right));
    // Each stroke of a doubled line stops at a doubled line crossing on its side, which leaves
    // the corner between them open.
    let doubled_stop = |crossing: Style, open: u32, stop: u32| {
        if crossing == Style::Double {
            open
        } else {
            stop
        }
    };

    let vertical = [
        edge_strokes(
            lines.up,
            &columns,
            (0, up_bottom),
            [
                (0, doubled_stop(lines.left, rows.light.0, up_bottom)),
                (0, doubled_stop(lines.right, rows.light.0, up_bottom)),
            ],
        ),
        edge_strokes(
            lines.down,
            &columns,
            (down_top, height),
            [
                (doubled_stop(lines.left, rows.light.1, down_top), height),
                (doubled_stop(lines.right, rows.light.1, down_top), height),
            ],
        ),
    ];
    let horizontal = [
        edge_strokes(
            lines.right,
            &rows,
            (right_left, width),
            [
                (doubled_stop(lines.up, columns.light.1, right_left), width),
                (doubled_stop(lines.down, columns.light.1, right_left), width),
            ],
        ),
        edge_strokes(
            lines.left,
            &rows,
            (0, left_right),
            [
                (0, doubled_stop(lines.up, columns.light.0, left_right)),
                (0, doubled_stop(lines.down, columns.light.0, left_right)),
            ],
        ),
    ];

    let mut fill = |(x0, x1): (u32, u32), (y0, y1): (u32, u32)| {
        canvas.fill_box(signed(x0), signed(y0), signed(x1), signed(y1), Shade::ON);
    };
    for (columns, rows) in vertical.into_iter().flatten().flatten() {
        fill(columns, rows);
    }
    for (rows, columns) in horizontal.into_iter().flatten().flatten() {
        fill(columns, rows);
    }
}

/// The slope-preserving overshoot past each corner that lets diagonals join across cells.
fn diagonal_overshoot(metrics: &CellMetrics) -> (f64, f64, f64, f64) {
    let width = f64::from(metrics.cell_width);
    let height = f64::from(metrics.cell_height);
    (
        width,
        height,
        (width / height).min(1.0),
        (height / width).min(1.0),
    )
}

pub(super) fn light_diagonal_upper_right_to_lower_left(metrics: &CellMetrics, canvas: &mut Canvas) {
    let (width, height, slope_x, slope_y) = diagonal_overshoot(metrics);
    canvas.line(
        (width + 0.5 * slope_x, -0.5 * slope_y),
        (-0.5 * slope_x, height + 0.5 * slope_y),
        f64::from(Thickness::Light.pixels(metrics.box_thickness)),
    );
}

pub(super) fn light_diagonal_upper_left_to_lower_right(metrics: &CellMetrics, canvas: &mut Canvas) {
    let (width, height, slope_x, slope_y) = diagonal_overshoot(metrics);
    canvas.line(
        (-0.5 * slope_x, -0.5 * slope_y),
        (width + 0.5 * slope_x, height + 0.5 * slope_y),
        f64::from(Thickness::Light.pixels(metrics.box_thickness)),
    );
}

pub(super) fn light_diagonal_cross(metrics: &CellMetrics, canvas: &mut Canvas) {
    light_diagonal_upper_right_to_lower_left(metrics, canvas);
    light_diagonal_upper_left_to_lower_right(metrics, canvas);
}

/// A rounded corner joining the cell's center lines from two edges.
pub(super) fn arc(
    metrics: &CellMetrics,
    canvas: &mut Canvas,
    corner: Corner,
    thickness: Thickness,
) {
    let thick_px = thickness.pixels(metrics.box_thickness);
    let width = f64::from(metrics.cell_width);
    let height = f64::from(metrics.cell_height);
    let thick = f64::from(thick_px);
    let center_x = f64::from(metrics.cell_width.saturating_sub(thick_px) / 2) + thick / 2.0;
    let center_y = f64::from(metrics.cell_height.saturating_sub(thick_px) / 2) + thick / 2.0;
    let radius = width.min(height) / 2.0;
    // How far from the center the middle control points sit, as a fraction of the radius.
    let control = 0.25 * radius;

    let (vertical_edge, vertical_end, horizontal_end, sign_x, sign_y) = match corner {
        Corner::TopLeft => (0.0, center_y - radius, 0.0, -1.0, -1.0),
        Corner::TopRight => (0.0, center_y - radius, width, 1.0, -1.0),
        Corner::BottomLeft => (height, center_y + radius, 0.0, -1.0, 1.0),
        Corner::BottomRight => (height, center_y + radius, width, 1.0, 1.0),
    };
    let mut path = SpritePath::default();
    path.move_to(center_x, vertical_edge);
    path.line_to(center_x, vertical_end);
    path.curve_to(
        center_x,
        center_y + sign_y * control,
        center_x + sign_x * control,
        center_y,
        center_x + sign_x * radius,
        center_y,
    );
    path.line_to(horizontal_end, center_y);
    canvas.stroke_path(path, thick, LineCap::Butt);
}

fn dash_horizontal(
    metrics: &CellMetrics,
    canvas: &mut Canvas,
    count: u32,
    thick_px: u32,
    desired_gap: u32,
) {
    // Tiling dashes leave half a gap at each side, so `count` dashes take `count` gaps.
    let gap_count = count;
    if metrics.cell_width < count + gap_count {
        hline_middle(metrics, canvas, Thickness::Light);
        return;
    }
    // Gaps never take more than half the width, or the dashes would look wrong.
    let gap_width = signed(desired_gap.min(metrics.cell_width / (2 * count)));
    let count = signed(count);
    let total_dash_width = signed(metrics.cell_width) - signed(gap_count) * gap_width;
    let dash_width = total_dash_width.div_euclid(count);
    let mut extra = total_dash_width.rem_euclid(count);
    let y = signed(metrics.cell_height.saturating_sub(thick_px) / 2);
    let mut x = gap_width.div_euclid(2);
    for _ in 0..count {
        let mut x1 = x + dash_width;
        // Leftover pixels widen dashes, where they show less than in gaps.
        if extra > 0 {
            extra -= 1;
            x1 += 1;
        }
        hline(canvas, x, x1, y, thick_px);
        x = x1 + gap_width;
    }
}

fn dash_vertical(
    metrics: &CellMetrics,
    canvas: &mut Canvas,
    count: u32,
    thick_px: u32,
    desired_gap: u32,
) {
    // One full gap at the bottom joins solid characters below without a visible half gap.
    let gap_count = count;
    if metrics.cell_height < count + gap_count {
        vline_middle(metrics, canvas, Thickness::Light);
        return;
    }
    let gap_height = signed(desired_gap.min(metrics.cell_height / (2 * count)));
    let count = signed(count);
    let total_dash_height = signed(metrics.cell_height) - signed(gap_count) * gap_height;
    let dash_height = total_dash_height.div_euclid(count);
    let mut extra = total_dash_height.rem_euclid(count);
    let x = signed(metrics.cell_width.saturating_sub(thick_px) / 2);
    let mut y = 0;
    for _ in 0..count {
        let mut y1 = y + dash_height;
        if extra > 0 {
            extra -= 1;
            y1 += 1;
        }
        vline(canvas, y, y1, x, thick_px);
        y = y1 + gap_height;
    }
}
