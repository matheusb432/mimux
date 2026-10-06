use leptos::{html, prelude::*};
use leptos_use::{UseEventListenerOptions, use_event_listener, use_event_listener_with_options};
use mimux_models::SessionName;
use wasm_bindgen::JsCast;

use super::super::{
    terminal_model::terminal_tabs::{VisibleTerminalTab, step_workspace_context},
    terminal_rail_gesture::TerminalRailGesture,
    terminal_state::{SessionGeneration, TerminalSessionsContext},
};
use crate::views::projects::workspace_navigation::ProjectWorkspaceNavigation;

struct Gesture {
    pointer: i32,
    x: i32,
    y: i32,
    name: SessionName,
    horizontal: bool,
}

impl Gesture {
    fn start(
        event: &web_sys::PointerEvent,
        node: NodeRef<html::Div>,
        name: SessionName,
    ) -> Option<Self> {
        if event.pointer_type() != "touch" || !event.is_primary() || event.button() != 0 {
            return None;
        }
        if event
            .target()
            .and_then(|target| target.dyn_into::<web_sys::Element>().ok())
            .is_some_and(|target| {
                target
                    .closest("input, textarea, select, [contenteditable], [role=slider], dialog")
                    .ok()
                    .flatten()
                    .is_some()
            })
        {
            return None;
        }
        node.get_untracked()?;
        Some(Self {
            pointer: event.pointer_id(),
            x: event.client_x(),
            y: event.client_y(),
            name,
            horizontal: false,
        })
    }

    fn track(&mut self, event: &web_sys::PointerEvent, node: NodeRef<html::Div>) -> bool {
        let dx = event.client_x() - self.x;
        let dy = event.client_y() - self.y;
        if !self.horizontal {
            if dx.abs().max(dy.abs()) < 10 {
                return true;
            }
            if dy.abs() >= dx.abs() {
                return false;
            }
            self.horizontal = true;
            if let Some(node) = node.get_untracked() {
                let _ = node.set_pointer_capture(event.pointer_id());
            }
        }
        true
    }
}

#[component]
pub(in crate::views::terminal) fn WorkspaceContent(
    children: Children,
    tabs: Memo<Vec<VisibleTerminalTab>>,
    visible: Signal<bool>,
    generation: SessionGeneration,
) -> impl IntoView {
    let node = NodeRef::<html::Div>::new();
    let gesture = StoredValue::new(None::<Gesture>);
    let suppress_click = StoredValue::new(false);
    let terminals = expect_context::<TerminalSessionsContext>();
    let rail_gesture = expect_context::<TerminalRailGesture>();
    let resolve = Callback::new(move |direction| {
        let name = terminals.active_terminal.get_untracked()?;
        tabs.with_untracked(|tabs| step_workspace_context(tabs, &name, direction))
    });
    let workspace = expect_context::<ProjectWorkspaceNavigation>();
    Effect::new(move |_| {
        terminals.active_terminal.track();
        workspace.section.track();
        visible.track();
        gesture.set_value(None);
    });
    let _ = use_event_listener(window(), leptos::ev::blur, move |_| gesture.set_value(None));
    let _ = use_event_listener(window(), leptos::ev::resize, move |_| {
        gesture.set_value(None);
    });
    let _ = use_event_listener(node, leptos::ev::pointerdown, move |event| {
        gesture.set_value(None);
        suppress_click.set_value(false);
        if workspace.project.with_untracked(Option::is_none) {
            return;
        }
        gesture.set_value(
            terminals
                .active_terminal
                .get_untracked()
                .and_then(|name| Gesture::start(&event, node, name)),
        );
    });
    let _ = use_event_listener(node, leptos::ev::pointermove, move |event| {
        gesture.update_value(|state| {
            let Some(drag) = state
                .as_mut()
                .filter(|drag| drag.pointer == event.pointer_id())
            else {
                return;
            };
            let was_horizontal = drag.horizontal;
            if !drag.track(&event, node) {
                *state = None;
                return;
            }
            if !drag.horizontal {
                return;
            }
            suppress_click.set_value(true);
            let displacement = event.client_x() - drag.x;
            if was_horizontal {
                rail_gesture.track(generation, displacement);
            } else {
                rail_gesture.begin(generation, displacement, resolve);
            }
        });
    });
    let _ = use_event_listener(node, leptos::ev::pointerup, move |event| {
        let drag = gesture.try_update_value(Option::take).flatten();
        let Some(drag) = drag.filter(|drag| drag.pointer == event.pointer_id() && drag.horizontal)
        else {
            return;
        };
        if terminals.active_terminal.get_untracked().as_ref() != Some(&drag.name) {
            return;
        }
        rail_gesture.release(generation, event.client_x() - drag.x);
    });
    let _ = use_event_listener(node, leptos::ev::pointercancel, move |_| {
        rail_gesture.cancel(generation);
        gesture.set_value(None);
    });
    let _ = use_event_listener(node, leptos::ev::lostpointercapture, move |event| {
        if event.target() == event.current_target() && gesture.with_value(Option::is_some) {
            rail_gesture.cancel(generation);
            gesture.set_value(None);
        }
    });
    let _ = use_event_listener_with_options(
        node,
        leptos::ev::click,
        move |event| {
            if event.detail() != 0 && suppress_click.get_value() {
                event.prevent_default();
                event.stop_propagation();
                suppress_click.set_value(false);
            }
        },
        UseEventListenerOptions::default().capture(true),
    );
    view! {
        <div
            node_ref=node
            class="workspace-swipe-content"
            data-hidden=move || (!visible.get()).to_string()
        >
            {children()}
        </div>
    }
}
