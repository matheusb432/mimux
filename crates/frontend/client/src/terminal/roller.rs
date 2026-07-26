//! On-screen analog scroll roller driven by animation frames.
//!
//! Pure velocity and tick calculations live in [`crate::input::mouse`].

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use leptos::prelude::*;
use send_wrapper::SendWrapper;
use wasm_bindgen::prelude::*;

use crate::{
    app::TermInput,
    input::mouse::{roller_velocity, velocity_to_ticks},
};

const TRACK_HALF_PX: f64 = 60.0;
const DEADZONE_PX: f64 = 8.0;
const MAX_TICKS_PER_SEC: f64 = 24.0;
const FRAME_MS: f64 = 16.0;

type RafClosureHolder = Rc<RefCell<Option<Closure<dyn FnMut()>>>>;

/// Renders a fixed drag control that emits signed wheel ticks and recenters on release.
#[component]
pub fn ScrollRoller() -> impl IntoView {
    let ti = use_context::<TermInput>().expect("TermInput ctx");
    let offset = RwSignal::new(0.0_f64); // knob centre offset, px (down = +)
    let active = RwSignal::new(false);
    let center_y = Rc::new(Cell::new(0.0_f64));

    // A plain Cell remains readable after the Leptos owner is disposed.
    let alive = Rc::new(Cell::new(true));
    on_cleanup({
        // SendWrapper satisfies cleanup bounds for values confined to the WASM thread.
        let sw_alive = SendWrapper::new(Rc::clone(&alive));
        move || sw_alive.set(false)
    });

    let on_start = {
        let center_y = center_y.clone();
        let alive = Rc::clone(&alive);
        move |ev: web_sys::TouchEvent| {
            ev.prevent_default();
            if let Some(t) = ev.touches().get(0) {
                center_y.set(f64::from(t.client_y()));
            }
            let was_active = active.get_untracked();
            active.set(true);
            if !was_active {
                start_drive(ti, offset, active, Rc::clone(&alive));
            }
        }
    };
    let on_move = {
        let center_y = center_y.clone();
        move |ev: web_sys::TouchEvent| {
            ev.prevent_default();
            if let Some(t) = ev.touches().get(0) {
                let dy =
                    (f64::from(t.client_y()) - center_y.get()).clamp(-TRACK_HALF_PX, TRACK_HALF_PX);
                offset.set(dy);
            }
        }
    };
    let on_end = move |_ev: web_sys::TouchEvent| {
        active.set(false);
        offset.set(0.0);
    };

    view! {
        <div
            class="fixed right-[calc(8px+env(safe-area-inset-right,0px))] top-[40%] -translate-y-1/2 z-[12] w-11 h-[132px] rounded-[22px] bg-surface border border-line grid place-items-center touch-none transition-opacity duration-[120ms]"
            class:opacity-90=move || active.get()
            class:opacity-50=move || !active.get()
        >
            <div
                class="knob w-9 h-9 rounded-full bg-surface2 border border-accent"
                style=move || format!("transform:translateY({}px)", offset.get())
                on:touchstart=on_start
                on:touchmove=on_move
                on:touchend=on_end
            ></div>
        </div>
    }
}

/// Schedules a WASM closure for the next animation frame.
fn schedule(cb: &Closure<dyn FnMut()>) {
    if let Some(win) = web_sys::window() {
        let _ = win.request_animation_frame(cb.as_ref().unchecked_ref());
    }
}

/// Drives wheel ticks until the drag ends or the component unmounts.
///
/// The callback retains itself between frames and clears that reference when it stops.
fn start_drive(
    ti: TermInput,
    offset: RwSignal<f64>,
    active: RwSignal<bool>,
    alive: Rc<Cell<bool>>,
) {
    let acc = Rc::new(Cell::new(0.0_f64));
    let holder: RafClosureHolder = Rc::new(RefCell::new(None));
    let holder2 = holder.clone();
    *holder.borrow_mut() = Some(Closure::wrap(Box::new(move || {
        // Check component lifetime before reading arena-backed signals.
        if !alive.get() {
            holder2.borrow_mut().take();
            return;
        }
        if !active.get_untracked() {
            // Dropping the retained callback stops the frame loop.
            holder2.borrow_mut().take();
            return;
        }
        let v = roller_velocity(offset.get_untracked(), TRACK_HALF_PX, DEADZONE_PX);
        let mut a = acc.get();
        let ticks = velocity_to_ticks(v, MAX_TICKS_PER_SEC, FRAME_MS, &mut a);
        acc.set(a);
        if ticks != 0
            && let Some(f) = ti.scroll_wheel.get_untracked()
        {
            (f)(ticks);
        }
        if let Some(cb) = holder2.borrow().as_ref() {
            schedule(cb);
        }
    }) as Box<dyn FnMut()>));
    if let Some(cb) = holder.borrow().as_ref() {
        schedule(cb);
    }
}
