use leptos::{html, prelude::*};
use leptos_use_event_listener::{
    UseEventListenerOptions, use_event_listener, use_event_listener_with_options,
};
use wasm_bindgen::JsCast;

use super::super::{
    disclosure::Disclosure,
    guided_tour::{GuidedTourAnchor, GuidedTourUnseenMark},
    lucide_icon::LucideIcon,
};

/// Supplies a collapsible surface immediately below a tab rail.
#[slot]
pub struct TabRailDrawer {
    pub disclosure: Disclosure,
    #[prop(into)]
    pub label: Signal<String>,
    #[prop(optional)]
    pub tour_anchor: Option<GuidedTourAnchor>,
    /// Marks the closed handle while the drawer holds a guide the user never opened.
    #[prop(optional, into)]
    pub guide_unseen: Signal<bool>,
    pub children: ChildrenFn,
}

#[component]
pub(super) fn TabRailDrawerSurface(drawer: TabRailDrawer) -> impl IntoView {
    let TabRailDrawer {
        disclosure,
        label,
        tour_anchor,
        guide_unseen,
        children,
    } = drawer;
    let surface = NodeRef::new();
    install_drawer_gesture(surface, disclosure);

    view! {
        <div
            node_ref=surface
            class="ui-tab-rail-drawer"
            on:keydown=move |event| disclosure.close_on_escape(&event)
        >
            <div
                class="ui-tab-rail-drawer-motion"
                data-open=move || disclosure.is_open().to_string()
            >
                <button
                    node_ref=disclosure.trigger_ref()
                    type="button"
                    class="ui-tab-rail-control ui-tab-rail-drawer-trigger"
                    data-tour=tour_anchor.map(GuidedTourAnchor::value)
                    aria-label=move || label.get()
                    title=move || label.get()
                    aria-expanded=move || disclosure.is_open().to_string()
                    on:click=move |_| disclosure.toggle()
                >
                    <span class="ui-tab-rail-drawer-grip" aria-hidden="true">
                        <span class="ui-tab-rail-drawer-chevron">
                            <LucideIcon icon=icondata::LuChevronDown size=16 />
                        </span>
                        <GuidedTourUnseenMark shown=Signal::derive(move || {
                            guide_unseen.get() && !disclosure.is_open()
                        }) />
                    </span>
                </button>
                <div
                    class="ui-tab-rail-drawer-panel"
                    inert=move || !disclosure.is_open()
                    aria-hidden=move || (!disclosure.is_open()).to_string()
                    role="region"
                    aria-label=move || label.get()
                >
                    {children()}
                </div>
            </div>
        </div>
    }
}

pub(super) fn install_drawer_gesture(node: NodeRef<html::Div>, disclosure: Disclosure) {
    let start = StoredValue::new(None::<(i32, i32, i32)>);
    let dragged = StoredValue::new(false);
    let _ = use_event_listener(node, leptos::ev::pointerdown, move |event| {
        dragged.set_value(false);
        start.set_value((event.is_primary() && event.button() == 0).then_some((
            event.pointer_id(),
            event.client_x(),
            event.client_y(),
        )));
        if let Some(trigger) = event
            .target()
            .and_then(|target| target.dyn_into::<web_sys::Element>().ok())
            .and_then(|target| target.closest(".ui-tab-rail-drawer-trigger").ok().flatten())
        {
            let _ = trigger.set_pointer_capture(event.pointer_id());
        }
    });
    let _ = use_event_listener(node, leptos::ev::pointermove, move |event| {
        let Some((pointer, x, y)) = start.get_value() else {
            return;
        };
        if event.pointer_id() != pointer {
            return;
        }
        let dx = event.client_x() - x;
        let dy = event.client_y() - y;
        if dx.abs().max(dy.abs()) < 10 {
            return;
        }
        start.set_value(None);
        if dy.abs() <= dx.abs() {
            return;
        }
        dragged.set_value(true);
        if let Some(node) = node.get_untracked() {
            let _ = node.set_pointer_capture(pointer);
        }
        if dy > 0 {
            disclosure.open();
        } else {
            disclosure.close_and_focus_trigger();
        }
    });
    let _ = use_event_listener(node, leptos::ev::pointerup, move |_| start.set_value(None));
    let _ = use_event_listener(node, leptos::ev::pointercancel, move |_| {
        start.set_value(None);
        dragged.set_value(true);
    });
    let _ = use_event_listener_with_options(
        node,
        leptos::ev::click,
        move |event| {
            if event.detail() != 0 && dragged.get_value() {
                event.prevent_default();
                event.stop_propagation();
                dragged.set_value(false);
            }
        },
        UseEventListenerOptions::default().capture(true),
    );
}
