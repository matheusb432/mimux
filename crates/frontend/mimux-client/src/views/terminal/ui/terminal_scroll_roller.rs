//! On-screen analog scroll roller driven by animation frames.
//!
//! Pure velocity and tick calculations live in the terminal model.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use leptos::prelude::*;
use mimux_ui_contracts::test_ids;
use send_wrapper::SendWrapper;
use wasm_bindgen::prelude::*;

use super::super::{
    terminal_model::terminal_pointer_input::{roller_velocity, velocity_to_ticks},
    terminal_state::{TerminalSessionsContext, TerminalWheelGesture},
};

const TRACK_HALF_PX: f64 = 60.0;
const DEADZONE_PX: f64 = 8.0;
const MAX_TICKS_PER_SEC: f64 = 24.0;
const FRAME_MS: f64 = 16.0;

type AnimationFrameCallbackHolder = Rc<RefCell<Option<Closure<dyn FnMut()>>>>;

/// Renders a fixed drag control that emits signed wheel ticks and recenters on release.
#[component]
pub fn ScrollRoller() -> impl IntoView {
    let terminal_sessions_ctx = expect_context::<TerminalSessionsContext>();
    let roller_offset_px = RwSignal::new(0.0_f64);
    let drag_active = RwSignal::new(false);
    let drag_center_y_px = Rc::new(Cell::new(0.0_f64));

    // A plain Cell remains readable after the Leptos owner is disposed.
    let component_alive = Rc::new(Cell::new(true));
    on_cleanup({
        // SendWrapper satisfies cleanup bounds for values confined to the WASM thread.
        let wrapped_component_alive = SendWrapper::new(Rc::clone(&component_alive));
        move || wrapped_component_alive.set(false)
    });

    let handle_touch_start = {
        let drag_center_y_px = drag_center_y_px.clone();
        let component_alive = Rc::clone(&component_alive);
        move |event: web_sys::TouchEvent| {
            event.prevent_default();
            if let Some(touch) = event.touches().get(0) {
                drag_center_y_px.set(f64::from(touch.client_y()));
            }
            let was_active = drag_active.get_untracked();
            if !was_active {
                let Some(wheel_gesture) =
                    terminal_sessions_ctx.map_active_capabilities_untracked(|capabilities| {
                        (capabilities.begin_wheel_gesture)()
                    })
                else {
                    return;
                };
                drag_active.set(true);
                start_scroll_drive(
                    wheel_gesture,
                    roller_offset_px,
                    drag_active,
                    Rc::clone(&component_alive),
                );
            }
        }
    };
    let handle_touch_move = {
        let drag_center_y_px = drag_center_y_px.clone();
        move |event: web_sys::TouchEvent| {
            event.prevent_default();
            if let Some(touch) = event.touches().get(0) {
                let drag_offset_px = (f64::from(touch.client_y()) - drag_center_y_px.get())
                    .clamp(-TRACK_HALF_PX, TRACK_HALF_PX);
                roller_offset_px.set(drag_offset_px);
            }
        }
    };
    let handle_touch_end = move |_event: web_sys::TouchEvent| {
        drag_active.set(false);
        roller_offset_px.set(0.0);
    };

    view! {
        <div
            class="fixed right-safe-area-right-compact-gutter top-2/5 -translate-y-1/2 z-(--z-floating-control) grid h-33 w-11 place-items-center rounded-full border border-line bg-surface touch-none transition-opacity duration-150 motion-reduce:transition-none"
            class:opacity-90=move || drag_active.get()
            class:opacity-50=move || !drag_active.get()
        >
            <div
                data-testid=test_ids::SCROLL_ROLLER_KNOB.value()
                class="w-9 h-9 rounded-full bg-surface2 border border-accent"
                style=move || format!("transform:translateY({}px)", roller_offset_px.get())
                on:touchstart=handle_touch_start
                on:touchmove=handle_touch_move
                on:touchend=handle_touch_end
            ></div>
        </div>
    }
}

/// Schedules a WASM closure for the next animation frame.
fn schedule_animation_frame(callback: &Closure<dyn FnMut()>) {
    if let Some(window) = web_sys::window() {
        let _ = window.request_animation_frame(callback.as_ref().unchecked_ref());
    }
}

/// Drives wheel ticks until the drag ends or the component unmounts.
///
/// The callback retains itself between frames and clears that reference when it stops.
fn start_scroll_drive(
    wheel_gesture: TerminalWheelGesture,
    roller_offset_px: RwSignal<f64>,
    drag_active: RwSignal<bool>,
    component_alive: Rc<Cell<bool>>,
) {
    let tick_remainder = Rc::new(Cell::new(0.0_f64));
    let callback_holder: AnimationFrameCallbackHolder = Rc::new(RefCell::new(None));
    let retained_callback = callback_holder.clone();
    *callback_holder.borrow_mut() = Some(Closure::wrap(Box::new(move || {
        // Check component lifetime before reading arena-backed signals.
        if !component_alive.get() {
            retained_callback.borrow_mut().take();
            return;
        }
        if !drag_active.get_untracked() {
            // Dropping the retained callback stops the frame loop.
            retained_callback.borrow_mut().take();
            return;
        }
        let velocity =
            roller_velocity(roller_offset_px.get_untracked(), TRACK_HALF_PX, DEADZONE_PX);
        let mut remainder = tick_remainder.get();
        let ticks = velocity_to_ticks(velocity, MAX_TICKS_PER_SEC, FRAME_MS, &mut remainder);
        tick_remainder.set(remainder);
        if ticks != 0 {
            wheel_gesture(ticks);
        }
        if let Some(callback) = retained_callback.borrow().as_ref() {
            schedule_animation_frame(callback);
        }
    }) as Box<dyn FnMut()>));
    if let Some(callback) = callback_holder.borrow().as_ref() {
        schedule_animation_frame(callback);
    }
}
