//! Leptos and browser-timer shell for native-keyboard Backspace repetition.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use gloo_timers::callback::{Interval, Timeout};
use leptos::prelude::*;
use send_wrapper::SendWrapper;

use super::super::{
    terminal_model::{
        terminal_backspace_repeat::{
            TerminalBackspaceRepeatEffect, TerminalBackspaceRepeatInput,
            TerminalBackspaceRepeatState, TerminalBackspaceRepeatTransition,
            TerminalRendererKeyEventFeed, transition_terminal_backspace_repeat,
        },
        terminal_input::{TERMINAL_KEY_REPEAT_DELAY_MS, TERMINAL_KEY_REPEAT_INTERVAL_MS},
    },
    terminal_session_state::TerminalSessionState,
    terminal_state::{SessionGeneration, TerminalSessionsContext},
};

const BACKSPACE_BYTES: [u8; 1] = [0x7f];

/// Connects renderer key emissions and focus state to one repeat driver.
pub(super) fn use_terminal_backspace_repeat(generation: SessionGeneration) {
    let terminal_session_state = expect_context::<TerminalSessionState>();
    let terminal_sessions_ctx = expect_context::<TerminalSessionsContext>();
    let driver = TerminalBackspaceRepeatDriver::new(Rc::new(move || {
        if !terminal_sessions_ctx.is_generation_active_untracked(generation) {
            return;
        }
        terminal_sessions_ctx.with_active_capabilities_untracked(|capabilities| {
            (capabilities.send)(&BACKSPACE_BYTES);
        });
    }));

    let renderer_key_event_feed = terminal_session_state.renderer_key_event_feed;
    let input_focused = terminal_sessions_ctx.input_focused;
    let key_event_driver = Rc::clone(&driver);
    Effect::new(move |_| {
        let TerminalRendererKeyEventFeed::Emitted(emission) = renderer_key_event_feed.get() else {
            return;
        };
        if !input_focused.get_untracked() {
            return;
        }
        key_event_driver.dispatch(TerminalBackspaceRepeatInput::Renderer(emission.event()));
    });

    let focus_driver = Rc::clone(&driver);
    Effect::new(move |_| {
        if !input_focused.get() {
            focus_driver.dispatch(TerminalBackspaceRepeatInput::FocusLost);
        }
    });

    on_cleanup({
        let cleanup_driver = SendWrapper::new(driver);
        move || cleanup_driver.dispatch(TerminalBackspaceRepeatInput::Disposed)
    });
}

struct TerminalBackspaceRepeatDriver {
    state: Cell<TerminalBackspaceRepeatState>,
    delay: RefCell<Option<Timeout>>,
    interval: RefCell<Option<Interval>>,
    send_backspace: Rc<dyn Fn()>,
}

impl TerminalBackspaceRepeatDriver {
    fn new(send_backspace: Rc<dyn Fn()>) -> Rc<Self> {
        Rc::new(Self {
            state: Cell::new(TerminalBackspaceRepeatState::Idle),
            delay: RefCell::new(None),
            interval: RefCell::new(None),
            send_backspace,
        })
    }

    fn dispatch(self: &Rc<Self>, input: TerminalBackspaceRepeatInput) {
        match transition_terminal_backspace_repeat(self.state.get(), input) {
            TerminalBackspaceRepeatTransition::InputIgnored { state } => self.state.set(state),
            TerminalBackspaceRepeatTransition::Applied { state, effect } => {
                self.state.set(state);
                self.apply(effect);
            }
        }
    }

    fn apply(self: &Rc<Self>, effect: TerminalBackspaceRepeatEffect) {
        match effect {
            TerminalBackspaceRepeatEffect::StartDelay => self.start_delay(),
            TerminalBackspaceRepeatEffect::CancelTimers => self.cancel_timers(),
            TerminalBackspaceRepeatEffect::SendBackspace => (self.send_backspace)(),
            TerminalBackspaceRepeatEffect::SendBackspaceAndStartInterval => {
                (self.send_backspace)();
                self.start_interval();
            }
            TerminalBackspaceRepeatEffect::SendBackspaceAndCancelTimers => {
                (self.send_backspace)();
                self.cancel_timers();
            }
        }
    }

    fn handle_delay(driver: &std::rc::Weak<Self>) {
        let Some(driver) = driver.upgrade() else {
            return;
        };
        driver.delay.borrow_mut().take();
        driver.dispatch(TerminalBackspaceRepeatInput::DelayElapsed);
    }

    fn handle_interval(driver: &std::rc::Weak<Self>) {
        let Some(driver) = driver.upgrade() else {
            return;
        };
        driver.dispatch(TerminalBackspaceRepeatInput::IntervalElapsed);
    }

    fn start_delay(self: &Rc<Self>) {
        self.cancel_timers();
        let driver = Rc::downgrade(self);
        let delay = Timeout::new(TERMINAL_KEY_REPEAT_DELAY_MS, move || {
            Self::handle_delay(&driver);
        });
        self.delay.borrow_mut().replace(delay);
    }

    fn start_interval(self: &Rc<Self>) {
        self.cancel_timers();
        let driver = Rc::downgrade(self);
        let interval = Interval::new(TERMINAL_KEY_REPEAT_INTERVAL_MS, move || {
            Self::handle_interval(&driver);
        });
        self.interval.borrow_mut().replace(interval);
    }

    fn cancel_timers(&self) {
        self.delay.borrow_mut().take();
        self.interval.borrow_mut().take();
    }
}
