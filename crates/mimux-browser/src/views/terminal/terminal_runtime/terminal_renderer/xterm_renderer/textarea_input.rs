use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use gloo_timers::callback::Timeout;
use wasm_bindgen::{JsCast, prelude::Closure};

type EventClosure = Closure<dyn FnMut(web_sys::Event)>;
const BACKSPACE_PLACEHOLDER: &str = "\u{200b}";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Composition {
    Idle,
    Active,
    Settling,
}

struct TextareaState {
    textarea: web_sys::HtmlTextAreaElement,
    composition: Cell<Composition>,
    settlement: RefCell<Option<Timeout>>,
}

impl TextareaState {
    fn restore_placeholder(&self) {
        if self.composition.get() != Composition::Idle {
            return;
        }
        self.textarea.set_value(BACKSPACE_PLACEHOLDER);
        let _ = self.textarea.set_selection_range(1, 1);
    }

    fn settle(self: Rc<Self>) {
        self.settlement.borrow_mut().take();
        let state = Rc::downgrade(&self);
        // xterm reads committed composition and keyCode 229 edits in an earlier zero-delay task.
        let timeout = Timeout::new(0, move || {
            if let Some(state) = state.upgrade() {
                state.settlement.borrow_mut().take();
                state.composition.set(Composition::Idle);
                state.restore_placeholder();
            }
        });
        self.settlement.borrow_mut().replace(timeout);
    }
}

pub(super) struct TextareaInput {
    state: Rc<TextareaState>,
    listeners: Vec<(&'static str, EventClosure)>,
}

impl TextareaInput {
    pub(super) fn new(
        textarea: web_sys::HtmlTextAreaElement,
        send_backspace: Rc<dyn Fn()>,
    ) -> Self {
        let state = Rc::new(TextareaState {
            textarea,
            composition: Cell::new(Composition::Idle),
            settlement: RefCell::new(None),
        });
        let mut listeners = Vec::new();

        let focus_state = Rc::clone(&state);
        listeners.push((
            "focus",
            Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
                focus_state.restore_placeholder();
            }),
        ));

        let start_state = Rc::clone(&state);
        listeners.push((
            "compositionstart",
            Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
                start_state.settlement.borrow_mut().take();
                start_state.composition.set(Composition::Active);
            }),
        ));

        let end_state = Rc::clone(&state);
        listeners.push((
            "compositionend",
            Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
                end_state.composition.set(Composition::Settling);
                Rc::clone(&end_state).settle();
            }),
        ));

        let input_state = Rc::clone(&state);
        listeners.push((
            "input",
            Closure::<dyn FnMut(web_sys::Event)>::new(move |event: web_sys::Event| {
                let Some(event) = event.dyn_ref::<web_sys::InputEvent>() else {
                    return;
                };
                if event.is_composing() || input_state.composition.get() != Composition::Idle {
                    return;
                }
                if matches!(
                    event.input_type().as_str(),
                    "deleteContentBackward"
                        | "deleteWordBackward"
                        | "deleteSoftLineBackward"
                        | "deleteHardLineBackward"
                ) {
                    send_backspace();
                    // Restore before xterm's pending keyCode 229 reader can send the same deletion.
                    input_state.restore_placeholder();
                }
            }),
        ));

        for (name, callback) in &listeners {
            let _ = state
                .textarea
                .add_event_listener_with_callback(name, callback.as_ref().unchecked_ref());
        }
        state.restore_placeholder();
        Self { state, listeners }
    }

    pub(super) fn after_xterm_input(&self) {
        if self.state.composition.get() == Composition::Idle {
            Rc::clone(&self.state).settle();
        }
    }

    pub(super) fn allows_xterm_key_event(&self, event: &web_sys::KeyboardEvent) -> bool {
        // Returning false leaves native editing enabled and prevents a second send from keydown.
        !(matches!(event.type_().as_str(), "keydown" | "keypress")
            && event.key() == "Backspace"
            && !event.ctrl_key()
            && !event.alt_key()
            && !event.meta_key()
            && !event.is_composing()
            && self.state.composition.get() == Composition::Idle)
    }
}

impl Drop for TextareaInput {
    fn drop(&mut self) {
        self.state.settlement.borrow_mut().take();
        for (name, callback) in &self.listeners {
            let _ = self
                .state
                .textarea
                .remove_event_listener_with_callback(name, callback.as_ref().unchecked_ref());
        }
    }
}
