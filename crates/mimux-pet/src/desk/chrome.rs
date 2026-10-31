//! The desk's X11 chrome, the menu and the usage widget, drawn in the Solid box palette of
//! `crate::palette` with the terminal's font: each piece a block whose far side and base sit in
//! shade. The Iced panels share the same palette through `panel_window::style`.

pub(super) mod typeface;

pub(super) use palette::{ALERT, CLAWD, DONE, FACE, FAINT, INK, LIP, MUTED, SIDE, WELL};

use super::scale::Scale;
use crate::{
    canvas::{Canvas, Rgba, to_f32},
    palette,
    panel_window::style::{LINE_PX, PIXEL_PX, TEXT_SIZE},
};

const METER_CELL_GAP_PX: f32 = 2.0;

/// The chrome's lengths at one of the shared sizes, in whole screen pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct ChromeMetrics {
    pub(super) text_size_px: f32,
    pub(super) line_height_px: usize,
    /// One of Clawd's art pixels: the corner notch and a meter cell.
    pub(super) pixel_px: usize,
    /// Borders, rules, and the focus marker.
    pub(super) hairline_px: usize,
    pub(super) meter_gap_px: usize,
}

impl ChromeMetrics {
    pub(super) fn at(scale: Scale) -> Self {
        let factor = scale.chrome_factor();
        Self {
            text_size_px: TEXT_SIZE * factor,
            line_height_px: whole_px(LINE_PX * factor),
            pixel_px: whole_px(PIXEL_PX * factor),
            hairline_px: whole_px(factor).max(1),
            meter_gap_px: whole_px(METER_CELL_GAP_PX * factor),
        }
    }
}

/// A rectangle on a canvas, in whole pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct PixelRect {
    pub(super) left_px: usize,
    pub(super) top_px: usize,
    pub(super) width_px: usize,
    pub(super) height_px: usize,
}

impl PixelRect {
    pub(super) fn right_px(&self) -> usize {
        self.left_px + self.width_px
    }

    pub(super) fn bottom_px(&self) -> usize {
        self.top_px + self.height_px
    }

    pub(super) fn contains(&self, (x_px, y_px): (usize, usize)) -> bool {
        (self.left_px..self.right_px()).contains(&x_px)
            && (self.top_px..self.bottom_px()).contains(&y_px)
    }
}

pub(super) fn fill(canvas: &mut Canvas, rect: PixelRect, color: Rgba) {
    canvas.fill_rect(
        to_f32(rect.left_px),
        to_f32(rect.top_px),
        to_f32(rect.right_px()),
        to_f32(rect.bottom_px()),
        color,
    );
}

/// How deep a block's shaded far side and base sit at one of the shared sizes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct BlockEdges {
    /// The far side, one of Clawd's pixels wide, starting `base_px` below the top.
    pub(super) side_px: usize,
    pub(super) base_px: usize,
    /// The lit top edge of the face.
    pub(super) lip_px: usize,
}

impl BlockEdges {
    pub(super) fn at(metrics: &ChromeMetrics) -> Self {
        Self {
            side_px: metrics.pixel_px,
            base_px: metrics.pixel_px / 2,
            lip_px: 2 * metrics.hairline_px,
        }
    }
}

/// A block of Clawd's material filling `rect`: a `FACE` lit along its top edge, its far side and
/// base in `SIDE`, and the corner above the far side left transparent.
pub(super) fn draw_block(canvas: &mut Canvas, rect: PixelRect, edges: BlockEdges) {
    let face_bottom_px = rect.bottom_px().saturating_sub(edges.base_px);
    fill(
        canvas,
        PixelRect {
            left_px: rect.left_px,
            top_px: rect.top_px + edges.base_px,
            width_px: edges.side_px,
            height_px: rect.height_px.saturating_sub(edges.base_px),
        },
        SIDE,
    );
    fill(
        canvas,
        PixelRect {
            top_px: face_bottom_px,
            height_px: edges.base_px,
            ..rect
        },
        SIDE,
    );
    let face = PixelRect {
        left_px: rect.left_px + edges.side_px,
        top_px: rect.top_px,
        width_px: rect.width_px.saturating_sub(edges.side_px),
        height_px: face_bottom_px.saturating_sub(rect.top_px),
    };
    fill(canvas, face, FACE);
    fill(
        canvas,
        PixelRect {
            height_px: edges.lip_px.min(face.height_px),
            ..face
        },
        LIP,
    );
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "chrome lengths are small, non-negative, and rounded to whole pixels"
)]
pub(super) fn whole_px(length_px: f32) -> usize {
    length_px.round().max(0.0) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_block_leaves_only_the_corner_above_its_far_side_clear() {
        let metrics = ChromeMetrics::at(Scale::One);
        let edges = BlockEdges::at(&metrics);
        let mut canvas = Canvas::new(40, 30);
        draw_block(
            &mut canvas,
            PixelRect {
                left_px: 0,
                top_px: 0,
                width_px: 40,
                height_px: 30,
            },
            edges,
        );

        assert_eq!(canvas.pixel(0, 0), Rgba::TRANSPARENT);
        assert_eq!(
            canvas.pixel(edges.side_px - 1, edges.base_px - 1),
            Rgba::TRANSPARENT
        );
        assert_eq!(canvas.pixel(0, edges.base_px), SIDE);
        assert_eq!(canvas.pixel(39, 29), SIDE);
        assert_eq!(canvas.pixel(edges.side_px, 0), LIP);
        assert_eq!(canvas.pixel(20, 15), FACE);
    }

    #[test]
    fn metrics_grow_in_whole_pixels_with_the_shared_size_and_never_shrink() {
        let sizes = Scale::ALL.map(ChromeMetrics::at);
        assert_eq!(sizes.map(|metrics| metrics.pixel_px), [6, 6, 6, 9, 12, 18]);
        assert_eq!(
            sizes.map(|metrics| metrics.line_height_px),
            [22, 22, 22, 33, 44, 66]
        );
        assert_eq!(sizes.map(|metrics| metrics.hairline_px), [1, 1, 1, 2, 2, 3]);
    }
}
