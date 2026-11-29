//! Application-lifetime foreground and network recovery notifications.

use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
};

use leptos::prelude::*;
use mimux_transport::Millis;
use num_traits::ToPrimitive as _;
use send_wrapper::SendWrapper;

const RESUME_EVENT_COALESCE_MS: Millis = 50;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ForegroundGeneration(u64);

#[derive(Clone, Copy)]
struct ForegroundState {
    visible: bool,
    generation: ForegroundGeneration,
}

#[derive(Clone, Copy)]
pub(crate) enum ForegroundEvent {
    Hidden,
    Resumed,
}

type ForegroundListener = Rc<dyn Fn(ForegroundEvent)>;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct ForegroundListenerId(u64);

#[derive(Default)]
struct ForegroundListeners {
    next_id: Cell<u64>,
    callbacks: RefCell<BTreeMap<ForegroundListenerId, ForegroundListener>>,
    resumed_at: Cell<Option<Millis>>,
}

#[derive(Clone)]
pub(crate) struct ForegroundContext {
    state: RwSignal<ForegroundState>,
    listeners: SendWrapper<Rc<ForegroundListeners>>,
}

impl ForegroundContext {
    pub(crate) fn generation(&self) -> ForegroundGeneration {
        self.state.get().generation
    }

    pub(crate) fn is_visible(&self) -> bool {
        self.state.get().visible
    }

    pub(crate) fn is_visible_untracked(&self) -> bool {
        self.state
            .try_get_untracked()
            .is_some_and(|state| state.visible)
    }

    pub(crate) fn subscribe(
        &self,
        listener: impl Fn(ForegroundEvent) + 'static,
    ) -> ForegroundSubscription {
        let id = ForegroundListenerId(self.listeners.next_id.get());
        self.listeners.next_id.set(id.0.wrapping_add(1));
        self.listeners
            .callbacks
            .borrow_mut()
            .insert(id, Rc::new(listener));
        ForegroundSubscription {
            listeners: Rc::clone(&self.listeners),
            id,
        }
    }

    fn notify(&self, event: ForegroundEvent) {
        let listeners: Vec<_> = self
            .listeners
            .callbacks
            .borrow()
            .values()
            .cloned()
            .collect();
        for listener in listeners {
            listener(event);
        }
    }

    fn hide(&self) {
        if !self.is_visible_untracked() {
            return;
        }
        crate::shared::streaming::page_hidden();
        self.state.update(|state| state.visible = false);
        self.notify(ForegroundEvent::Hidden);
    }

    fn resume(&self) {
        let now = now_ms();
        if self.is_visible_untracked()
            && self
                .listeners
                .resumed_at
                .get()
                .is_some_and(|previous| now.saturating_sub(previous) < RESUME_EVENT_COALESCE_MS)
        {
            return;
        }
        self.listeners.resumed_at.set(Some(now));
        self.start_generation();
    }

    /// Reopens every stream and refreshes what follows the foreground, as a return to the page
    /// does, such as when the server answers again.
    pub(crate) fn reconnect(&self) {
        if self.is_visible_untracked() {
            self.start_generation();
        }
    }

    fn start_generation(&self) {
        crate::shared::streaming::retry_session_soon();
        crate::shared::streaming::page_shown();
        self.state.update(|state| {
            state.visible = true;
            state.generation.0 = state.generation.0.wrapping_add(1);
        });
        self.notify(ForegroundEvent::Resumed);
    }
}

pub(crate) struct ForegroundSubscription {
    listeners: Rc<ForegroundListeners>,
    id: ForegroundListenerId,
}

impl Drop for ForegroundSubscription {
    fn drop(&mut self) {
        self.listeners.callbacks.borrow_mut().remove(&self.id);
    }
}

pub(crate) fn provide_foreground() {
    let context = ForegroundContext {
        state: RwSignal::new(ForegroundState {
            visible: !document().hidden(),
            generation: ForegroundGeneration::default(),
        }),
        listeners: SendWrapper::new(Rc::new(ForegroundListeners::default())),
    };
    provide_context(context.clone());
    let visibility = context.clone();
    let _ = leptos_use_event_listener::use_event_listener(
        document(),
        leptos::ev::visibilitychange,
        move |_| {
            if document().hidden() {
                visibility.hide();
            } else {
                visibility.resume();
            }
        },
    );
    let page_show = context.clone();
    let _ = leptos_use_event_listener::use_event_listener(
        window(),
        leptos::ev::pageshow,
        move |event| {
            if event.persisted() && !document().hidden() {
                page_show.resume();
            }
        },
    );
    // A page leaving, or entering the back-forward cache, runs no scripts until it shows again,
    // so it would leave its session to idle out on the server.
    let _ =
        leptos_use_event_listener::use_event_listener(window(), leptos::ev::pagehide, move |_| {
            crate::shared::streaming::close_session();
        });
    let online = context.clone();
    let _ =
        leptos_use_event_listener::use_event_listener(window(), leptos::ev::online, move |_| {
            if !document().hidden() {
                online.resume();
            }
        });
    on_cleanup(move || context.listeners.callbacks.borrow_mut().clear());
}

pub(crate) fn now_ms() -> Millis {
    web_sys::window()
        .and_then(|window| window.performance())
        .and_then(|performance| performance.now().to_u64())
        .unwrap_or(0)
}
