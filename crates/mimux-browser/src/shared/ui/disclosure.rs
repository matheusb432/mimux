//! Reusable disclosure state and dismissal behavior.

use std::time::Duration;

use leptos::{html, leptos_dom::helpers::set_timeout_with_handle, prelude::*};
use leptos_use_on_click_outside::on_click_outside;

use super::reduced_motion::prefers_reduced_motion;

// Keep the panel mounted through --transition-duration-exit.
const PANEL_EXIT_DURATION: Duration = Duration::from_millis(120);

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
        self.open.update(bool::toggle);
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

/// Keeps the panel mounted through its exit. The caller makes it inert as soon as it closes.
pub(crate) fn use_presence(open: impl Fn() -> bool + Send + Sync + 'static) -> ReadSignal<bool> {
    use_presence_with_exit(open, PANEL_EXIT_DURATION)
}

pub(crate) fn use_presence_with_exit(
    open: impl Fn() -> bool + Send + Sync + 'static,
    duration: Duration,
) -> ReadSignal<bool> {
    let open = Memo::new(move |_| open());
    let (mounted, set_mounted) = signal(open.get_untracked());
    Effect::new(move |_| {
        if open.get() {
            set_mounted.set(true);
            return;
        }
        if !mounted.get_untracked() {
            return;
        }
        let delay = panel_exit_delay(duration, prefers_reduced_motion());
        if delay.is_zero() {
            set_mounted.set(false);
            return;
        }
        let unmount = move || {
            if !open.get_untracked() {
                set_mounted.set(false);
            }
        };
        match set_timeout_with_handle(unmount, delay) {
            Ok(handle) => on_cleanup(move || handle.clear()),
            Err(_) => set_mounted.set(false),
        }
    });
    mounted
}

const fn panel_exit_delay(duration: Duration, reduced_motion: bool) -> Duration {
    if reduced_motion {
        Duration::ZERO
    } else {
        duration
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_exit_preserves_the_requested_duration_unless_motion_is_reduced() {
        let duration = Duration::from_millis(320);
        assert_eq!(panel_exit_delay(duration, false), duration);
        assert_eq!(panel_exit_delay(duration, true), Duration::ZERO);
    }
}
