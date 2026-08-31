#[cfg(target_arch = "wasm32")]
use leptos::leptos_dom::helpers::request_animation_frame;
use leptos::{html, prelude::*};
#[cfg(target_arch = "wasm32")]
use wasm_bindgen::JsCast;

use super::{
    icon_button::{IconButton, IconButtonTone},
    lucide_icon::LucideIcon,
};

/// Identifies one item's valid position inside its current ordered collection.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ReorderableListPlacement {
    index: usize,
    item_count: usize,
}

impl ReorderableListPlacement {
    /// Constructs a placement when the index exists in the collection.
    #[must_use]
    pub const fn try_new(index: usize, item_count: usize) -> Option<Self> {
        if index < item_count {
            Some(Self { index, item_count })
        } else {
            None
        }
    }

    /// Reports whether the item has a predecessor.
    #[must_use]
    pub const fn can_move_up(self) -> bool {
        self.index > 0
    }

    /// Reports whether the item has a successor.
    #[must_use]
    pub const fn can_move_down(self) -> bool {
        self.index.saturating_add(1) < self.item_count
    }

    const fn position(self) -> usize {
        self.index.saturating_add(1)
    }
}

/// Renders one keyed list item and animates changes to its collection position.
#[component]
pub fn ReorderableListItem(
    children: Children,
    #[prop(into)] placement: Signal<Option<ReorderableListPlacement>>,
    #[prop(optional, into)] test_id: Option<String>,
) -> impl IntoView {
    let item = NodeRef::<html::Div>::new();
    #[cfg(target_arch = "wasm32")]
    install_reorder_motion(placement, item);

    view! {
        <div
            node_ref=item
            data-testid=test_id
            role="listitem"
            aria-posinset=move || placement.get().map(|placement| placement.position().to_string())
            aria-setsize=move || placement.get().map(|placement| placement.item_count.to_string())
            class="flex min-h-touch-target w-full items-stretch border-b border-line bg-transparent last:border-b-0 motion-safe:transition-transform motion-safe:duration-200 motion-safe:ease-out motion-reduce:transition-none"
        >
            {children()}
        </div>
    }
}

/// Renders primary content, using a button when an activation callback is provided.
#[component]
pub fn ReorderableListItemContent(
    children: Children,
    #[prop(optional_no_strip)] on_click: Option<Callback<()>>,
    #[prop(optional, into)] aria_label: MaybeProp<String>,
) -> impl IntoView {
    let children = children();
    if let Some(on_click) = on_click {
        view! {
            <button
                type="button"
                class="flex min-h-touch-target min-w-0 flex-1 items-center gap-3 border-0 bg-transparent px-3 py-2.5 text-left text-text cursor-pointer hover:bg-surface2 focus:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-accent"
                aria-label=move || aria_label.get()
                on:click=move |_| on_click.run(())
            >
                {children}
            </button>
        }
            .into_any()
    } else {
        view! {
            <div class="flex min-h-touch-target min-w-0 flex-1 items-center gap-3 px-3 py-2.5 text-left text-text">
                {children}
            </div>
        }
            .into_any()
    }
}

/// Renders the standard move and remove controls for a [`ReorderableListItem`].
#[component]
pub fn ReorderableListItemControls(
    #[prop(into)] placement: Signal<Option<ReorderableListPlacement>>,
    on_move_up: Callback<()>,
    on_move_down: Callback<()>,
    on_remove: Callback<()>,
    #[prop(into)] move_up_label: Signal<String>,
    #[prop(into)] move_down_label: Signal<String>,
    #[prop(into)] remove_label: Signal<String>,
    #[prop(optional, into)] move_pending: Signal<bool>,
    #[prop(optional, into)] remove_pending: Signal<bool>,
    #[prop(optional, into)] remove_disabled: Signal<bool>,
) -> impl IntoView {
    let move_up_disabled = Signal::derive(move || {
        move_pending.get()
            || !placement
                .get()
                .is_some_and(ReorderableListPlacement::can_move_up)
    });
    let move_down_disabled = Signal::derive(move || {
        move_pending.get()
            || !placement
                .get()
                .is_some_and(ReorderableListPlacement::can_move_down)
    });
    let remove_unavailable = Signal::derive(move || remove_pending.get() || remove_disabled.get());

    view! {
        <div class="flex flex-none items-center gap-1 pr-1">
            <IconButton
                compact=true
                aria_label_signal=move_up_label
                aria_busy=move_pending
                disabled=move_up_disabled
                on_click=on_move_up
            >
                <LucideIcon icon=icondata::LuChevronUp size=16 />
            </IconButton>
            <IconButton
                compact=true
                aria_label_signal=move_down_label
                aria_busy=move_pending
                disabled=move_down_disabled
                on_click=on_move_down
            >
                <LucideIcon icon=icondata::LuChevronDown size=16 />
            </IconButton>
            <IconButton
                compact=true
                tone=IconButtonTone::Danger
                aria_label_signal=remove_label
                aria_busy=remove_pending
                disabled=remove_unavailable
                on_click=on_remove
            >
                <LucideIcon icon=icondata::LuTrash2 size=16 />
            </IconButton>
        </div>
    }
}

#[cfg(target_arch = "wasm32")]
fn install_reorder_motion(
    placement: Signal<Option<ReorderableListPlacement>>,
    item: NodeRef<html::Div>,
) {
    let top_pixels_previous = StoredValue::new(None::<f64>);
    let animation_revision = RwSignal::new(0_u64);

    Effect::new(move |_| {
        let revision = animation_revision.get_untracked().wrapping_add(1);
        animation_revision.set(revision);
        if placement.get().is_none() {
            top_pixels_previous.set_value(None);
            return;
        }

        request_animation_frame(move || {
            if animation_revision.try_get_untracked() != Some(revision) {
                return;
            }
            let Some(element) = item.get_untracked() else {
                return;
            };
            let element: web_sys::HtmlElement = element.unchecked_into();
            let top_pixels = f64::from(element.offset_top());
            let displacement_pixels = top_pixels_previous
                .get_value()
                .and_then(|previous| reorder_displacement_pixels(previous, top_pixels));
            top_pixels_previous.set_value(Some(top_pixels));

            let Some(displacement_pixels) = displacement_pixels else {
                return;
            };
            if prefers_reduced_motion() {
                return;
            }

            // Rewind to the previous screen position, then let the shared transition settle the
            // stable DOM node into its new layout position on the next frame.
            let style = web_sys::HtmlElement::style(&element);
            let _ = style.set_property("transition", "none");
            let _ =
                style.set_property("transform", &format!("translateY({displacement_pixels}px)"));

            request_animation_frame(move || {
                if animation_revision.try_get_untracked() != Some(revision) {
                    return;
                }
                let style = web_sys::HtmlElement::style(&element);
                let _ = style.remove_property("transition");
                let _ = style.set_property("transform", "translateY(0)");
            });
        });
    });
}

#[cfg(any(target_arch = "wasm32", test))]
fn reorder_displacement_pixels(top_pixels_previous: f64, top_pixels_current: f64) -> Option<f64> {
    let displacement_pixels = top_pixels_previous - top_pixels_current;
    (displacement_pixels.abs() >= 0.5).then_some(displacement_pixels)
}

#[cfg(target_arch = "wasm32")]
fn prefers_reduced_motion() -> bool {
    window()
        .match_media("(prefers-reduced-motion: reduce)")
        .ok()
        .flatten()
        .is_some_and(|query| query.matches())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placement_exposes_only_available_move_directions() {
        let first = ReorderableListPlacement::try_new(0, 3).unwrap();
        let middle = ReorderableListPlacement::try_new(1, 3).unwrap();
        let last = ReorderableListPlacement::try_new(2, 3).unwrap();

        assert!(!first.can_move_up());
        assert!(first.can_move_down());
        assert!(middle.can_move_up());
        assert!(middle.can_move_down());
        assert!(last.can_move_up());
        assert!(!last.can_move_down());
        assert_eq!(ReorderableListPlacement::try_new(3, 3), None);
    }

    #[test]
    fn swapped_rows_receive_equal_opposite_displacements() {
        assert_eq!(reorder_displacement_pixels(0.0, 48.0), Some(-48.0));
        assert_eq!(reorder_displacement_pixels(48.0, 0.0), Some(48.0));
        assert_eq!(reorder_displacement_pixels(48.0, 48.0), None);
    }
}
