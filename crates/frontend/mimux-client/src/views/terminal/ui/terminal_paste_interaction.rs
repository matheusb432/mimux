use std::{cell::Cell, rc::Rc};

use futures_util::future::{Either, select};
use gloo_timers::future::TimeoutFuture;
use leptos::{prelude::*, task::spawn_local};
use send_wrapper::SendWrapper;

use super::super::{
    TerminalSessionState,
    terminal_runtime::{ClipboardReadError, ClipboardReadRequest, request_clipboard_read},
};
use crate::shared::toast::ToastContext;

const CLIPBOARD_READ_TIMEOUT_MS: u32 = 5_000;

struct TerminalPasteInteractionState {
    pending_read_generation: RwSignal<Option<u64>>,
    next_read_generation: Cell<u64>,
    alive: Cell<bool>,
    terminal_session_state: TerminalSessionState,
    toasts: ToastContext,
}

impl TerminalPasteInteractionState {
    fn begin_read(&self) -> Option<u64> {
        if self.pending_read_generation.get_untracked().is_some() {
            return None;
        }
        let generation = self.next_read_generation.get().wrapping_add(1);
        self.next_read_generation.set(generation);
        self.pending_read_generation.set(Some(generation));
        Some(generation)
    }

    fn read_is_current(&self, generation: u64) -> bool {
        self.alive.get() && self.pending_read_generation.get_untracked() == Some(generation)
    }

    fn clear_current_read(&self, generation: u64) -> bool {
        if !self.read_is_current(generation) {
            return false;
        }
        self.pending_read_generation.set(None);
        true
    }

    fn focus_terminal(&self) {
        self.terminal_session_state
            .mounted_capabilities
            .with_untracked(|mounted| {
                if let Some(capabilities) = mounted.as_ref() {
                    (capabilities.focus)();
                }
            });
    }
}

#[derive(Clone)]
pub(super) struct TerminalPasteInteraction {
    state: SendWrapper<Rc<TerminalPasteInteractionState>>,
}

impl TerminalPasteInteraction {
    pub(super) fn new(terminal_session_state: TerminalSessionState, toasts: ToastContext) -> Self {
        let interaction = Self {
            state: SendWrapper::new(Rc::new(TerminalPasteInteractionState {
                pending_read_generation: RwSignal::new(None),
                next_read_generation: Cell::new(0),
                alive: Cell::new(true),
                terminal_session_state,
                toasts,
            })),
        };
        on_cleanup({
            let interaction = interaction.clone();
            move || interaction.dispose()
        });
        interaction
    }

    pub(super) fn is_pending(&self) -> bool {
        self.state.pending_read_generation.with(Option::is_some)
    }

    pub(super) fn can_paste(&self) -> bool {
        !self.is_pending()
            && self
                .state
                .terminal_session_state
                .mounted_capabilities
                .with(Option::is_some)
    }

    pub(super) fn paste_clipboard(&self) -> bool {
        if self.state.pending_read_generation.get_untracked().is_some() {
            return false;
        }
        if self
            .state
            .terminal_session_state
            .mounted_capabilities
            .with_untracked(Option::is_none)
        {
            self.state.toasts.warning("Terminal is not ready for paste");
            return true;
        }

        // iOS requires readText to run synchronously within the activating tap.
        let request = match request_clipboard_read() {
            Ok(request) => request,
            Err(error) => {
                self.report_clipboard_error(error);
                self.state.focus_terminal();
                return true;
            }
        };
        let Some(generation) = self.state.begin_read() else {
            return false;
        };
        self.spawn_clipboard_read(request, generation);
        true
    }

    fn spawn_clipboard_read(&self, request: ClipboardReadRequest, generation: u64) {
        let interaction = self.clone();
        spawn_local(async move {
            let request = request.resolve();
            let timeout = TimeoutFuture::new(CLIPBOARD_READ_TIMEOUT_MS);
            futures_util::pin_mut!(request);
            futures_util::pin_mut!(timeout);
            match select(request, timeout).await {
                Either::Left((result, _)) => interaction.finish_clipboard_read(generation, result),
                Either::Right(((), _)) => interaction.handle_clipboard_read_timeout(generation),
            }
        });
    }

    fn finish_clipboard_read(&self, generation: u64, result: Result<String, ClipboardReadError>) {
        if !self.state.clear_current_read(generation) {
            return;
        }
        match result {
            Ok(text) if text.is_empty() => self.state.toasts.warning("Clipboard is empty"),
            Ok(text) => {
                let pasted = self
                    .state
                    .terminal_session_state
                    .mounted_capabilities
                    .with_untracked(|mounted| {
                        let Some(capabilities) = mounted.as_ref() else {
                            return false;
                        };
                        (capabilities.paste)(&text);
                        true
                    });
                if !pasted {
                    self.state.toasts.warning("Terminal is not ready for paste");
                }
            }
            Err(error) => self.report_clipboard_error(error),
        }
        self.state.focus_terminal();
    }

    fn handle_clipboard_read_timeout(&self, generation: u64) {
        if !self.state.clear_current_read(generation) {
            return;
        }
        self.state.toasts.warning("Clipboard read timed out");
        self.state.focus_terminal();
    }

    fn report_clipboard_error(&self, error: ClipboardReadError) {
        match error {
            ClipboardReadError::Unsupported => self
                .state
                .toasts
                .warning("Clipboard paste is unavailable in this browser"),
            ClipboardReadError::Rejected => {
                self.state.toasts.warning("Clipboard access was denied");
            }
        }
    }

    fn dispose(&self) {
        if !self.state.alive.replace(false) {
            return;
        }
        self.state.pending_read_generation.set(None);
    }
}
