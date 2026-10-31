//! Reusable disclosure state and dismissal behavior.

use leptos::{html, prelude::*};
use leptos_use_on_click_outside::on_click_outside;

/// Controls a disclosure and the DOM references needed for dismissal and focus return.
#[derive(Clone, Copy)]
pub struct Disclosure {
    open: RwSignal<bool>,
    container: NodeRef<html::Div>,
    trigger: NodeRef<html::Button>,
}

impl Disclosure {
    /// Returns the reference to attach to the element containing the trigger and disclosed content.
    pub fn container_ref(self) -> NodeRef<html::Div> {
        self.container
    }

    /// Returns the reference to attach to the button that toggles the disclosure.
    pub fn trigger_ref(self) -> NodeRef<html::Button> {
        self.trigger
    }

    /// Reports whether the disclosed content is open.
    pub fn is_open(self) -> bool {
        self.open.get()
    }

    pub fn is_open_untracked(self) -> bool {
        self.open.get_untracked()
    }

    pub fn open(self) {
        self.open.set(true);
    }

    /// Toggles the disclosed content.
    pub fn toggle(self) {
        self.open.update(|open| *open = !*open);
    }

    /// Closes the disclosed content without moving focus.
    pub fn close(self) {
        self.open.set(false);
    }

    /// Closes the disclosure and restores focus to its trigger.
    pub fn close_and_focus_trigger(self) {
        self.close();

        if let Some(trigger) = self.trigger.get() {
            let _ = trigger.focus();
        }
    }

    /// Closes an open disclosure on Escape and restores focus to its trigger.
    pub fn close_on_escape(self, event: &web_sys::KeyboardEvent) {
        if event.key() != "Escape" || !self.open.get_untracked() {
            return;
        }

        event.prevent_default();
        event.stop_propagation();
        self.close_and_focus_trigger();
    }
}

/// Creates disclosure state with an initial open value and outside-click dismissal.
pub fn use_disclosure_with_initial(open_initial: bool) -> Disclosure {
    let disclosure = Disclosure {
        open: RwSignal::new(open_initial),
        container: NodeRef::new(),
        trigger: NodeRef::new(),
    };
    let _ = on_click_outside(disclosure.container, move |_| disclosure.close());

    disclosure
}
