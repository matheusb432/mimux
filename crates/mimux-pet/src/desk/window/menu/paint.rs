//! Draws the menu as a block of Mimo's material: the status strip sunk into its top, rules
//! between groups, the sessions waiting on the user, and each other row's label with the state of
//! the window it switches.

use super::{
    super::session_rows::paint_session_row,
    model::{MenuLayout, MenuMetrics, MenuState, StripTone, switch_state_label},
};
use crate::{
    canvas::{Canvas, Rgba},
    desk::{
        chrome::{
            self, ACCENT, ALERT, BlockEdges, DONE, FAINT, INK, LIP, MUTED, PixelRect, WELL,
            typeface::{Typesetter, Weight},
        },
        menu::{MenuAction, MenuItem},
    },
};

pub(super) fn paint(
    canvas: &mut Canvas,
    state: &MenuState,
    layout: &MenuLayout,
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
    chrome::fill(canvas, layout.strip, WELL);
    for placed in &layout.strip_texts {
        let (weight, color) = strip_ink(placed.tone);
        typesetter.draw(
            canvas,
            (placed.left_px, placed.top_px),
            chrome.line_height_px,
            &placed.text,
            weight,
            color,
        );
    }
    for rule in &layout.rules {
        chrome::fill(canvas, *rule, WELL);
    }
    for (row, (item, rect)) in state.items.iter().zip(&layout.rows).enumerate() {
        let rect = *rect;
        let is_focused = state.focused_row == Some(row);
        if is_focused {
            chrome::fill(canvas, rect, LIP);
            let marker = PixelRect {
                width_px: metrics.marker_px,
                ..rect
            };
            chrome::fill(canvas, marker, ACCENT);
        }
        let text_left_px = rect.left_px + metrics.padding_x_px;
        let line_top_px = rect.top_px + (rect.height_px - chrome.line_height_px) / 2;
        let mut write = |left_px: usize, text: &str, weight: Weight, color: Rgba| {
            typesetter.draw(
                canvas,
                (left_px, line_top_px),
                chrome.line_height_px,
                text,
                weight,
                color,
            );
        };
        match item {
            MenuItem::Session(waiting) => paint_session_row(
                canvas,
                typesetter,
                (rect, metrics.padding_x_px, chrome.line_height_px),
                layout.session_columns,
                waiting,
            ),
            MenuItem::Action {
                action: MenuAction::Quit,
                label,
            } => write(text_left_px, label, Weight::Regular, FAINT),
            MenuItem::Action { label, .. } => write(text_left_px, label, Weight::Regular, INK),
            MenuItem::Switch { label, is_on, .. } => {
                write(text_left_px, label, Weight::Regular, INK);
                let state_label = switch_state_label(*is_on);
                let state_left_px =
                    rect.right_px() - metrics.padding_x_px - typesetter.width_px(state_label);
                typesetter.draw(
                    canvas,
                    (state_left_px, line_top_px),
                    chrome.line_height_px,
                    state_label,
                    Weight::Regular,
                    MUTED,
                );
            }
        }
    }
}

fn strip_ink(tone: StripTone) -> (Weight, Rgba) {
    match tone {
        StripTone::Label | StripTone::Suffix => (Weight::Regular, MUTED),
        StripTone::Asking => (Weight::Bold, ACCENT),
        StripTone::Done => (Weight::Bold, DONE),
        StripTone::Quiet => (Weight::Regular, FAINT),
        StripTone::Percent => (Weight::Bold, INK),
        StripTone::NearlySpent => (Weight::Bold, ALERT),
    }
}
