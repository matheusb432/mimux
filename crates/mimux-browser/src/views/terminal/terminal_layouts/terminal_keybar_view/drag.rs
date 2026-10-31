use leptos::{html, prelude::*};
use leptos_i18n::td_string;
use leptos_use_interval_fn::{Pausable, UseIntervalFnOptions, use_interval_fn_with_options};
use mimux_i18n::use_i18n;
use mimux_models::TerminalActionId;
use wasm_bindgen::JsCast;

use super::KeybarEditorState;
use crate::shared::ui::{
    lucide_icon::LucideIcon, reorderable_list_item::REORDERABLE_LIST_ITEM_SELECTOR,
};

/// Distance from a list edge within which a held drag scrolls the list.
const KEYBAR_AUTOSCROLL_EDGE_PX: f64 = 48.0;
const KEYBAR_AUTOSCROLL_STEP_PX: i32 = 18;
const KEYBAR_AUTOSCROLL_INTERVAL_MS: u64 = 40;

/// Vertical viewport extent of one reorderable keybar row.
#[derive(Clone, Copy)]
struct KeybarRowBounds {
    top_px: f64,
    bottom_px: f64,
}

#[component]
pub(super) fn KeybarDragHandle(
    state: KeybarEditorState,
    target: TerminalActionId,
    scroll: NodeRef<html::Div>,
    label: Signal<String>,
) -> impl IntoView {
    let i18n = use_i18n();
    let handle = NodeRef::<html::Button>::new();
    let pointer = RwSignal::new(None::<i32>);
    let pointer_y = RwSignal::new(0.0);
    let advance = move || {
        if pointer.get_untracked().is_none() {
            return;
        }
        let Some(scroll) = scroll.get_untracked() else {
            return;
        };
        reorder_at_pointer(state, target, &scroll, pointer_y.get_untracked());
    };
    let Pausable { pause, resume, .. } = use_interval_fn_with_options(
        advance,
        KEYBAR_AUTOSCROLL_INTERVAL_MS,
        UseIntervalFnOptions::default().immediate(false),
    );
    let stop = Callback::new(move |()| {
        let active = pointer.get_untracked();
        pointer.set(None);
        pause();
        if let (Some(button), Some(id)) = (handle.get_untracked(), active)
            && button.has_pointer_capture(id)
        {
            let _ = button.release_pointer_capture(id);
        }
    });
    view! {
        <button
            type="button"
            node_ref=handle
            class="keybar-drag-handle"
            data-dragging=move || pointer.get().is_some().to_string()
            aria-label=move || {
                td_string!(i18n.get_locale(), terminal_editor.drag_action, label=label.get())
            }
            on:pointerdown=move |event| {
                if event.button() != 0 {
                    return;
                }
                event.prevent_default();
                pointer_y.set(f64::from(event.client_y()));
                pointer.set(Some(event.pointer_id()));
                state.selected.set(Some(target));
                if let Some(button) = handle.get_untracked() {
                    let _ = button.set_pointer_capture(event.pointer_id());
                    let _ = button.focus();
                }
                resume();
            }
            on:pointermove=move |event| {
                if pointer.get_untracked() == Some(event.pointer_id()) {
                    pointer_y.set(f64::from(event.client_y()));
                    advance();
                }
            }
            on:pointerup=move |_| stop.run(())
            on:pointercancel=move |_| stop.run(())
            on:lostpointercapture=move |_| stop.run(())
            on:click=move |_| state.selected.set(Some(target))
            on:keydown=move |event| {
                if event.key() == "Escape" {
                    stop.run(());
                }
            }
        >
            <LucideIcon icon=icondata::LuGripVertical size=18 />
        </button>
    }
}

fn reorder_at_pointer(
    state: KeybarEditorState,
    target: TerminalActionId,
    scroll: &web_sys::HtmlElement,
    pointer_y_px: f64,
) {
    let scroll_bounds = scroll.get_bounding_client_rect();
    let autoscroll_step_px =
        keybar_autoscroll_step_px(scroll_bounds.top(), scroll_bounds.bottom(), pointer_y_px);
    if autoscroll_step_px != 0 {
        scroll.set_scroll_top(scroll.scroll_top().saturating_add(autoscroll_step_px));
    }
    let Ok(rows) = scroll.query_selector_all(REORDERABLE_LIST_ITEM_SELECTOR) else {
        return;
    };
    let row_bounds = (0..rows.length())
        .filter_map(|index| rows.item(index)?.dyn_into::<web_sys::Element>().ok())
        .map(|row| {
            let bounds = row.get_bounding_client_rect();
            KeybarRowBounds {
                top_px: bounds.top(),
                bottom_px: bounds.bottom(),
            }
        })
        .collect::<Vec<_>>();
    let destination = keybar_drop_index(&row_bounds, pointer_y_px);
    if state.placements().get(destination) != Some(&target) {
        let _ = state.mutate(|draft| draft.move_to(target, destination));
    }
}

/// Returns the signed scroll step for a pointer held near the top or bottom edge of the list.
fn keybar_autoscroll_step_px(scroll_top_px: f64, scroll_bottom_px: f64, pointer_y_px: f64) -> i32 {
    if pointer_y_px < scroll_top_px + KEYBAR_AUTOSCROLL_EDGE_PX {
        -KEYBAR_AUTOSCROLL_STEP_PX
    } else if pointer_y_px > scroll_bottom_px - KEYBAR_AUTOSCROLL_EDGE_PX {
        KEYBAR_AUTOSCROLL_STEP_PX
    } else {
        0
    }
}

/// Returns the row index a dragged row drops into for the pointer position.
///
/// The pointer selects the row it overlaps, the row above a gap it rests in,
/// the first row when above the list, and the last row when below it.
fn keybar_drop_index(row_bounds: &[KeybarRowBounds], pointer_y_px: f64) -> usize {
    let candidate_count = row_bounds
        .iter()
        .position(|row| pointer_y_px < row.bottom_px)
        .map_or(row_bounds.len(), |index| index + 1);
    row_bounds[..candidate_count]
        .iter()
        .rposition(|row| pointer_y_px >= row.top_px)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(bounds: &[(f64, f64)]) -> Vec<KeybarRowBounds> {
        bounds
            .iter()
            .map(|&(top_px, bottom_px)| KeybarRowBounds { top_px, bottom_px })
            .collect()
    }

    #[test]
    fn autoscroll_steps_only_within_the_list_edges() {
        assert_eq!(keybar_autoscroll_step_px(100.0, 500.0, 120.0), -18);
        assert_eq!(keybar_autoscroll_step_px(100.0, 500.0, 148.0), 0);
        assert_eq!(keybar_autoscroll_step_px(100.0, 500.0, 300.0), 0);
        assert_eq!(keybar_autoscroll_step_px(100.0, 500.0, 452.0), 0);
        assert_eq!(keybar_autoscroll_step_px(100.0, 500.0, 480.0), 18);
    }

    #[test]
    fn drop_index_follows_the_overlapped_row() {
        let rows = rows(&[(0.0, 50.0), (50.0, 100.0), (100.0, 150.0)]);

        assert_eq!(keybar_drop_index(&rows, 10.0), 0);
        assert_eq!(keybar_drop_index(&rows, 50.0), 1);
        assert_eq!(keybar_drop_index(&rows, 149.0), 2);
    }

    #[test]
    fn drop_index_clamps_outside_the_list_and_keeps_the_row_above_a_gap() {
        let rows = rows(&[(20.0, 60.0), (70.0, 110.0)]);

        assert_eq!(keybar_drop_index(&rows, 0.0), 0);
        assert_eq!(keybar_drop_index(&rows, 65.0), 0);
        assert_eq!(keybar_drop_index(&rows, 200.0), 1);
        assert_eq!(keybar_drop_index(&[], 40.0), 0);
    }
}
