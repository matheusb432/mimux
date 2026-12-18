//! Animates switches between screens, sessions, and sections with same-document view
//! transitions, which [the sibling stylesheet](view_transition.scss) styles by the animation's
//! name on the document element.
//!
//! A switch whose animation is `None`, or that starts while another switch's update runs, applies
//! at once; so does every switch while the platform asks for reduced motion, the page is hidden,
//! or the browser lacks `document.startViewTransition`.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use wasm_bindgen_futures::JsFuture;

// web-sys gates ViewTransition behind web_sys_unstable_apis.
mod bindings {
    use wasm_bindgen::prelude::*;

    #[wasm_bindgen]
    extern "C" {
        pub type ViewTransition;
        #[wasm_bindgen(method, getter)]
        pub fn ready(this: &ViewTransition) -> js_sys::Promise;
        #[wasm_bindgen(method, getter)]
        pub fn finished(this: &ViewTransition) -> js_sys::Promise;
        #[wasm_bindgen(method, js_name = skipTransition)]
        pub fn skip_transition(this: &ViewTransition);
    }
}

/// How a switch animates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SwitchAnimation {
    /// A deeper screen rises as its parent recedes.
    Push,
    /// The shown screen lowers as its parent returns.
    Pop,
    /// Content of a later destination slides in from the right.
    SlideNext,
    /// Content of an earlier destination slides in from the left.
    SlidePrevious,
    /// The page crossfades in place.
    Crossfade,
}

impl SwitchAnimation {
    /// The document element's attribute that names the running switch's animation.
    const ATTRIBUTE: &str = "data-switch";

    /// The attribute value the stylesheet selects on.
    const fn name(self) -> &'static str {
        match self {
            Self::Push => "push",
            Self::Pop => "pop",
            Self::SlideNext => "slide-next",
            Self::SlidePrevious => "slide-previous",
            Self::Crossfade => "crossfade",
        }
    }

    /// A history traversal by `delta` entries: back pops and forward pushes.
    pub(crate) const fn for_history_delta(delta: i32) -> Option<Self> {
        match delta {
            ..0 => Some(Self::Pop),
            0 => None,
            1.. => Some(Self::Push),
        }
    }

    /// The animation of a navigation started inside [`as_back`]: a push pops instead.
    const fn directed(self, back: bool) -> Self {
        match self {
            Self::Push if back => Self::Pop,
            animation => animation,
        }
    }
}

type PendingUpdate = Rc<Cell<Option<Box<dyn FnOnce()>>>>;

struct ActiveSwitch {
    transition: bindings::ViewTransition,
    pending: PendingUpdate,
    root: web_sys::Element,
}

thread_local! {
    static UPDATING: Cell<bool> = const { Cell::new(false) };
    static GOING_BACK: Cell<bool> = const { Cell::new(false) };
    static REPLAYING_EVENT: Cell<bool> = const { Cell::new(false) };
    static ACTIVE: RefCell<Option<ActiveSwitch>> = const { RefCell::new(None) };
}

/// Runs `navigation`, whose pushes animate as pops, for controls that step back.
pub(crate) fn as_back(navigation: impl FnOnce()) {
    let outer = GOING_BACK.replace(true);
    navigation();
    GOING_BACK.set(outer);
}

/// The animation a navigation requested as `animation` runs, given the [`as_back`] it runs in.
pub(crate) fn directed(animation: Option<SwitchAnimation>) -> Option<SwitchAnimation> {
    animation.map(|animation| animation.directed(GOING_BACK.get()))
}

/// Applies `update` as `animation`.
///
/// A switch that starts before the previous switch's update ran applies that update first, so
/// the latest switch wins.
pub(crate) fn switch_with(animation: Option<SwitchAnimation>, update: impl FnOnce() + 'static) {
    if UPDATING.get() {
        update();
        return;
    }
    flush_pending();
    let Some(animation) = animation else {
        update();
        return;
    };
    let document = leptos::prelude::document();
    match view_transition_start(&document) {
        Some(start) => start_transition(&document, &start, animation, Box::new(update)),
        None => update(),
    }
}

/// Holds a `popstate` from the listeners registered after the caller's and dispatches it again
/// inside a switch, so the page those listeners render animates as `animation`.
///
/// Leaves the event alone when it is such a dispatch, when the switch would not animate, or when
/// the browser already animated the traversal.
pub(crate) fn replay_popstate_in_switch(
    event: &web_sys::PopStateEvent,
    animation: Option<SwitchAnimation>,
) {
    if REPLAYING_EVENT.get() || UPDATING.get() {
        return;
    }
    let Some(animation) = animation else {
        return;
    };
    let animated_by_browser =
        js_sys::Reflect::get(event, &JsValue::from_str("hasUAVisualTransition"))
            .ok()
            .and_then(|value| value.as_bool())
            .unwrap_or(false);
    if animated_by_browser || view_transition_start(&leptos::prelude::document()).is_none() {
        return;
    }
    event.stop_immediate_propagation();
    let state = event.state();
    switch_with(Some(animation), move || {
        let init = web_sys::PopStateEventInit::new();
        init.set_state(&state);
        let Ok(replay) = web_sys::PopStateEvent::new_with_event_init_dict("popstate", &init) else {
            return;
        };
        REPLAYING_EVENT.set(true);
        let _ = leptos::prelude::window().dispatch_event(&replay);
        REPLAYING_EVENT.set(false);
    });
}

/// Whether the running `popstate` listener sees an event [`replay_popstate_in_switch`]
/// dispatched, whose traversal its first dispatch already reported.
pub(crate) fn replaying_popstate() -> bool {
    REPLAYING_EVENT.get()
}

fn view_transition_start(document: &web_sys::Document) -> Option<js_sys::Function> {
    if document.hidden() || super::ui::reduced_motion::prefers_reduced_motion() {
        return None;
    }
    js_sys::Reflect::get(document, &JsValue::from_str("startViewTransition"))
        .ok()?
        .dyn_into()
        .ok()
}

fn start_transition(
    document: &web_sys::Document,
    start: &js_sys::Function,
    animation: SwitchAnimation,
    update: Box<dyn FnOnce()>,
) {
    let pending: PendingUpdate = Rc::new(Cell::new(Some(update)));
    let Some(root) = document.document_element() else {
        run_update(pending.take());
        return;
    };
    let _ = root.set_attribute(SwitchAnimation::ATTRIBUTE, animation.name());
    let callback_update = Rc::clone(&pending);
    let callback: Closure<dyn FnMut() -> js_sys::Promise> = Closure::once(move || {
        run_update(callback_update.take());
        wasm_bindgen_futures::future_to_promise(async {
            // Leptos applies the update's DOM changes in microtasks, and a terminal it shows
            // refits on a zero timeout; the new rendering is captured after both.
            gloo_timers::future::TimeoutFuture::new(0).await;
            gloo_timers::future::TimeoutFuture::new(0).await;
            Ok(JsValue::UNDEFINED)
        })
    });
    let Ok(transition) = start.call1(document, callback.as_ref()) else {
        let _ = root.remove_attribute(SwitchAnimation::ATTRIBUTE);
        run_update(pending.take());
        return;
    };
    let transition = transition.unchecked_into::<bindings::ViewTransition>();
    // A second tap or a viewport resize can reject ready before the animation starts.
    let ready = JsFuture::from(transition.ready());
    let finished = JsFuture::from(transition.finished());
    ACTIVE.set(Some(ActiveSwitch {
        transition,
        pending: Rc::clone(&pending),
        root,
    }));
    wasm_bindgen_futures::spawn_local(async move {
        let _ = ready.await;
        let _ = finished.await;
        drop(callback);
        if ACTIVE.with_borrow(|active| {
            active
                .as_ref()
                .is_some_and(|active| Rc::ptr_eq(&active.pending, &pending))
        }) && let Some(active) = ACTIVE.take()
        {
            let _ = active.root.remove_attribute(SwitchAnimation::ATTRIBUTE);
        }
    });
}

/// Drop the outgoing snapshot and pending navigation. The browser still invokes
/// a skipped transition's update, which could otherwise navigate after its owner is gone.
pub(crate) fn cancel_switch() {
    if let Some(active) = ACTIVE.take() {
        active.pending.take();
        active.transition.skip_transition();
        let _ = active.root.remove_attribute(SwitchAnimation::ATTRIBUTE);
    }
}

pub(super) fn flush_pending() {
    let pending = ACTIVE.with_borrow(|active| active.as_ref()?.pending.take());
    if pending.is_some() {
        // Otherwise the browser may capture the destination on both sides of a double tap.
        cancel_switch();
        run_update(pending);
    }
}

fn run_update(pending: Option<Box<dyn FnOnce()>>) {
    let Some(update) = pending else {
        return;
    };
    UPDATING.set(true);
    update();
    UPDATING.set(false);
}

#[cfg(test)]
mod tests {
    use super::SwitchAnimation;

    #[test]
    fn history_traversals_pop_back_and_push_forward() {
        for (delta, expected) in [
            (-2, Some(SwitchAnimation::Pop)),
            (-1, Some(SwitchAnimation::Pop)),
            (0, None),
            (1, Some(SwitchAnimation::Push)),
        ] {
            assert_eq!(
                SwitchAnimation::for_history_delta(delta),
                expected,
                "{delta}"
            );
        }
    }

    #[test]
    fn stepping_back_turns_only_pushes_into_pops() {
        for animation in [
            SwitchAnimation::Pop,
            SwitchAnimation::SlideNext,
            SwitchAnimation::SlidePrevious,
            SwitchAnimation::Crossfade,
        ] {
            assert_eq!(animation.directed(true), animation);
        }
        assert_eq!(SwitchAnimation::Push.directed(true), SwitchAnimation::Pop);
        assert_eq!(SwitchAnimation::Push.directed(false), SwitchAnimation::Push);
    }
}
