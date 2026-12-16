//! Draws the card as a block of Mimo's menu material: its heading sunk into its top, then each
//! waiting session's row, the one under the pointer lit as the menu lights its focused row.

use super::{
    super::{menu::MenuMetrics, session_rows::paint_session_row},
    model::{CardLayout, HEADING_SUFFIX},
};
use crate::{
    canvas::Canvas,
    desk::{
        chrome::{
            self, ACCENT, BlockEdges, LIP, MUTED, PixelRect, WELL,
            typeface::{Typesetter, Weight},
        },
        waiting::WaitingRow,
    },
};

pub(super) fn paint(
    canvas: &mut Canvas,
    (rows, hovered_row): (&[WaitingRow], Option<usize>),
    layout: &CardLayout,
    metrics: &MenuMetrics,
    typesetter: &mut Typesetter,
) {
    let chrome = metrics.chrome;
    chrome::draw_block(
        canvas,
        PixelRect {
            left_px: 0,
            top_px: 0,
            width_px: layout.width_px,
            height_px: layout.height_px,
        },
        BlockEdges::at(&chrome),
    );
    chrome::fill(canvas, layout.heading, WELL);
    let heading_top_px = layout.heading.top_px + metrics.strip_inset_y_px;
    typesetter.draw(
        canvas,
        (layout.heading_text_left_px, heading_top_px),
        chrome.line_height_px,
        &layout.count,
        Weight::Bold,
        ACCENT,
    );
    typesetter.draw(
        canvas,
        (
            layout.heading_text_left_px + typesetter.width_px(&layout.count),
            heading_top_px,
        ),
        chrome.line_height_px,
        HEADING_SUFFIX,
        Weight::Regular,
        MUTED,
    );
    for (index, (row, rect)) in rows.iter().zip(&layout.rows).enumerate() {
        if hovered_row == Some(index) {
            chrome::fill(canvas, *rect, LIP);
            chrome::fill(
                canvas,
                PixelRect {
                    width_px: metrics.marker_px,
                    ..*rect
                },
                ACCENT,
            );
        }
        paint_session_row(
            canvas,
            typesetter,
            (*rect, metrics.padding_x_px, chrome.line_height_px),
            layout.columns,
            row,
        );
    }
}
