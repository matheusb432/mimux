//! Branch Drawing Characters, U+F5D0 to U+F60D, for git-like graphs in the terminal.
//!
//! Ported from Ghostty 1.3.1's `src/font/sprite/draw/branch.zig` (see `LICENSE-GHOSTTY`), which
//! follows the character set Kitty describes.

use tiny_skia::LineCap;

use super::{
    box_drawing::arc,
    canvas::{Canvas, Shade, SpritePath, signed},
    geometry::{Corner, Edge, Thickness, hline_middle, vline_middle, whole},
};
use crate::metrics::CellMetrics;

/// A circle, empty or filled, with lines from it to any of the cell's edges.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "each edge line and the fill are independent"
)]
struct BranchNode {
    up: bool,
    right: bool,
    down: bool,
    left: bool,
    filled: bool,
}

pub(super) fn draw(codepoint: u32, canvas: &mut Canvas, metrics: &CellMetrics) {
    use Corner::{BottomLeft, BottomRight, TopLeft, TopRight};

    let light = Thickness::Light;
    let arcs = |canvas: &mut Canvas, corners: &[Corner]| {
        for corner in corners {
            arc(metrics, canvas, *corner, light);
        }
    };
    match codepoint {
        0xF5D0 => hline_middle(metrics, canvas, light),
        0xF5D1 => vline_middle(metrics, canvas, light),
        0xF5D2 => fading_line(metrics, canvas, Edge::Right, light),
        0xF5D3 => fading_line(metrics, canvas, Edge::Left, light),
        0xF5D4 => fading_line(metrics, canvas, Edge::Bottom, light),
        0xF5D5 => fading_line(metrics, canvas, Edge::Top, light),
        0xF5D6 => arcs(canvas, &[BottomRight]),
        0xF5D7 => arcs(canvas, &[BottomLeft]),
        0xF5D8 => arcs(canvas, &[TopRight]),
        0xF5D9 => arcs(canvas, &[TopLeft]),
        0xF5DA => {
            vline_middle(metrics, canvas, light);
            arcs(canvas, &[TopRight]);
        }
        0xF5DB => {
            vline_middle(metrics, canvas, light);
            arcs(canvas, &[BottomRight]);
        }
        0xF5DC => arcs(canvas, &[TopRight, BottomRight]),
        0xF5DD => {
            vline_middle(metrics, canvas, light);
            arcs(canvas, &[TopLeft]);
        }
        0xF5DE => {
            vline_middle(metrics, canvas, light);
            arcs(canvas, &[BottomLeft]);
        }
        0xF5DF => arcs(canvas, &[TopLeft, BottomLeft]),
        0xF5E0 => {
            arcs(canvas, &[BottomLeft]);
            hline_middle(metrics, canvas, light);
        }
        0xF5E1 => {
            arcs(canvas, &[BottomRight]);
            hline_middle(metrics, canvas, light);
        }
        0xF5E2 => arcs(canvas, &[BottomRight, BottomLeft]),
        0xF5E3 => {
            arcs(canvas, &[TopLeft]);
            hline_middle(metrics, canvas, light);
        }
        0xF5E4 => {
            arcs(canvas, &[TopRight]);
            hline_middle(metrics, canvas, light);
        }
        0xF5E5 => arcs(canvas, &[TopRight, TopLeft]),
        0xF5E6 => {
            vline_middle(metrics, canvas, light);
            arcs(canvas, &[TopLeft, TopRight]);
        }
        0xF5E7 => {
            vline_middle(metrics, canvas, light);
            arcs(canvas, &[BottomLeft, BottomRight]);
        }
        0xF5E8 => {
            hline_middle(metrics, canvas, light);
            arcs(canvas, &[BottomLeft, TopLeft]);
        }
        0xF5E9 => {
            hline_middle(metrics, canvas, light);
            arcs(canvas, &[TopRight, BottomRight]);
        }
        0xF5EA => {
            vline_middle(metrics, canvas, light);
            arcs(canvas, &[TopLeft, BottomRight]);
        }
        0xF5EB => {
            vline_middle(metrics, canvas, light);
            arcs(canvas, &[TopRight, BottomLeft]);
        }
        0xF5EC => {
            hline_middle(metrics, canvas, light);
            arcs(canvas, &[TopLeft, BottomRight]);
        }
        0xF5ED => {
            hline_middle(metrics, canvas, light);
            arcs(canvas, &[TopRight, BottomLeft]);
        }
        0xF5EE..=0xF60D => {
            if let Some(node) = node_for_codepoint(codepoint) {
                branch_node(metrics, canvas, node, light);
            }
        }
        _ => {}
    }
}

/// U+F5EE to U+F60D pair a filled and an empty node for each set of edge lines.
fn node_for_codepoint(codepoint: u32) -> Option<BranchNode> {
    let edges = |up, right, down, left| BranchNode {
        up,
        right,
        down,
        left,
        filled: false,
    };
    let offset = codepoint.checked_sub(0xF5EE)?;
    let node = match offset / 2 {
        0 => edges(false, false, false, false),
        1 => edges(false, true, false, false),
        2 => edges(false, false, false, true),
        3 => edges(false, true, false, true),
        4 => edges(false, false, true, false),
        5 => edges(true, false, false, false),
        6 => edges(true, false, true, false),
        7 => edges(false, true, true, false),
        8 => edges(false, false, true, true),
        9 => edges(true, true, false, false),
        10 => edges(true, false, false, true),
        11 => edges(true, true, true, false),
        12 => edges(true, false, true, true),
        13 => edges(false, true, true, true),
        14 => edges(true, true, false, true),
        15 => edges(true, true, true, true),
        _ => return None,
    };
    Some(BranchNode {
        filled: offset % 2 == 0,
        ..node
    })
}

fn branch_node(metrics: &CellMetrics, canvas: &mut Canvas, node: BranchNode, thickness: Thickness) {
    let thick_px = thickness.pixels(metrics.box_thickness);
    let width = f64::from(metrics.cell_width);
    let height = f64::from(metrics.cell_height);
    let thick = f64::from(thick_px);

    let h_top = metrics.cell_height.saturating_sub(thick_px) / 2;
    let h_bottom = h_top.saturating_add(thick_px);
    let v_left = metrics.cell_width.saturating_sub(thick_px) / 2;
    let v_right = v_left.saturating_add(thick_px);

    // The center sits where box-drawing lines cross, which may be off center so lines stay on
    // whole pixels; the radius reaches the nearest edge.
    let center_x = f64::from(v_left) + thick / 2.0;
    let center_y = f64::from(h_top) + thick / 2.0;
    let radius = center_x
        .min(center_y)
        .min((width - center_x).min(height - center_y));

    if node.up {
        canvas.fill_box(
            signed(v_left),
            0,
            signed(v_right),
            whole((center_y - radius + thick / 2.0).ceil()),
            Shade::ON,
        );
    }
    if node.right {
        canvas.fill_box(
            whole((center_x + radius - thick / 2.0).floor()),
            signed(h_top),
            signed(metrics.cell_width),
            signed(h_bottom),
            Shade::ON,
        );
    }
    if node.down {
        canvas.fill_box(
            signed(v_left),
            whole((center_y + radius - thick / 2.0).floor()),
            signed(v_right),
            signed(metrics.cell_height),
            Shade::ON,
        );
    }
    if node.left {
        canvas.fill_box(
            0,
            signed(h_top),
            whole((center_x - radius + thick / 2.0).ceil()),
            signed(h_bottom),
            Shade::ON,
        );
    }

    let mut path = SpritePath::default();
    if node.filled {
        path.circle(center_x, center_y, radius);
        canvas.fill_path(path, Shade::ON);
    } else {
        path.circle(center_x, center_y, radius - thick / 2.0);
        canvas.stroke_path(path, thick, LineCap::Butt);
    }
}

/// A line from the cell's center line fading out toward `to`.
fn fading_line(metrics: &CellMetrics, canvas: &mut Canvas, to: Edge, thickness: Thickness) {
    let thick_px = thickness.pixels(metrics.box_thickness);
    let width = f64::from(metrics.cell_width);
    let height = f64::from(metrics.cell_height);

    let h_top = metrics.cell_height.saturating_sub(thick_px) / 2;
    let h_bottom = h_top.saturating_add(thick_px);
    let v_left = metrics.cell_width.saturating_sub(thick_px) / 2;
    let v_right = v_left.saturating_add(thick_px);

    let (mut alpha, step) = match to {
        Edge::Top => (0.0, 255.0 / height),
        Edge::Left => (0.0, 255.0 / width),
        Edge::Bottom => (255.0, -255.0 / height),
        Edge::Right => (255.0, -255.0 / width),
    };
    match to {
        Edge::Top | Edge::Bottom => {
            for y in 0..metrics.cell_height {
                for x in v_left..v_right {
                    canvas.pixel(signed(x), signed(y), coverage(alpha));
                }
                alpha += step;
            }
        }
        Edge::Left | Edge::Right => {
            for x in 0..metrics.cell_width {
                for y in h_top..h_bottom {
                    canvas.pixel(signed(x), signed(y), coverage(alpha));
                }
                alpha += step;
            }
        }
    }
}

/// A coverage value rounded from a float between 0 and 255.
fn coverage(value: f64) -> u8 {
    u8::try_from(whole(value.round()).clamp(0, 255)).unwrap_or(u8::MAX)
}
