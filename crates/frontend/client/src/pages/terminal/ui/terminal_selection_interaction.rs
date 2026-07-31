use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use futures_util::future::{Either, select};
use gloo_timers::future::TimeoutFuture;
use leptos::{prelude::*, task::spawn_local};
use send_wrapper::SendWrapper;

use super::super::{
    TerminalSessionState,
    terminal_model::{TerminalGridCell, TerminalSelectionDrag, TerminalSelectionEndpoints},
    terminal_runtime::{ClipboardWriteError, ClipboardWriteRequest, request_clipboard_write},
};
use crate::shared::toast::ToastContext;

const CLIPBOARD_WRITE_TIMEOUT_MS: u32 = 5_000;

struct TerminalSelectionInteractionState {
    selecting: RwSignal<bool>,
    pending_write_generation: RwSignal<Option<u64>>,
    next_write_generation: Cell<u64>,
    drag: RefCell<TerminalSelectionDrag>,
    captured_host: RefCell<Option<web_sys::HtmlElement>>,
    alive: Cell<bool>,
    terminal_session_state: TerminalSessionState,
    toasts: ToastContext,
}

impl TerminalSelectionInteractionState {
    fn begin_write(&self) -> Option<u64> {
        if self.pending_write_generation.get_untracked().is_some() {
            return None;
        }
        let generation = self.next_write_generation.get().wrapping_add(1);
        self.next_write_generation.set(generation);
        self.pending_write_generation.set(Some(generation));
        Some(generation)
    }

    fn write_is_current(&self, generation: u64) -> bool {
        self.alive.get() && self.pending_write_generation.get_untracked() == Some(generation)
    }

    fn clear_current_write(&self, generation: u64) -> bool {
        if !self.write_is_current(generation) {
            return false;
        }
        self.pending_write_generation.set(None);
        true
    }

    fn select(&self, endpoints: TerminalSelectionEndpoints) {
        self.terminal_session_state
            .mounted_capabilities
            .with_untracked(|mounted| {
                if let Some(capabilities) = mounted.as_ref() {
                    (capabilities.select)(endpoints.anchor, endpoints.focus);
                }
            });
    }

    fn clear_renderer_selection(&self) {
        self.terminal_session_state
            .mounted_capabilities
            .with_untracked(|mounted| {
                if let Some(capabilities) = mounted.as_ref() {
                    (capabilities.clear_selection)();
                }
            });
    }

    fn release_pointer(&self, pointer_id: i32) {
        let Some(host) = self.captured_host.borrow_mut().take() else {
            return;
        };
        if host.has_pointer_capture(pointer_id) {
            let _ = host.release_pointer_capture(pointer_id);
        }
    }

    fn reset_drag(&self) {
        if let Some(pointer_id) = self.drag.borrow_mut().reset() {
            self.release_pointer(pointer_id);
        } else {
            self.captured_host.borrow_mut().take();
        }
    }

    fn finish_selection(&self) {
        self.pending_write_generation.set(None);
        self.reset_drag();
        self.clear_renderer_selection();
        self.selecting.set(false);
    }
}

#[derive(Clone)]
pub(in crate::pages::terminal) struct TerminalSelectionInteraction {
    state: SendWrapper<Rc<TerminalSelectionInteractionState>>,
}

impl TerminalSelectionInteraction {
    pub(in crate::pages::terminal) fn new(
        terminal_session_state: TerminalSessionState,
        toasts: ToastContext,
    ) -> Self {
        let state = Rc::new(TerminalSelectionInteractionState {
            selecting: RwSignal::new(false),
            pending_write_generation: RwSignal::new(None),
            next_write_generation: Cell::new(0),
            drag: RefCell::new(TerminalSelectionDrag::default()),
            captured_host: RefCell::new(None),
            alive: Cell::new(true),
            terminal_session_state,
            toasts,
        });
        let interaction = Self {
            state: SendWrapper::new(state),
        };
        on_cleanup({
            let interaction = interaction.clone();
            move || interaction.dispose()
        });
        interaction
    }

    pub(in crate::pages::terminal) fn is_selecting(&self) -> bool {
        self.state.selecting.get()
    }

    pub(in crate::pages::terminal) fn is_selecting_untracked(&self) -> bool {
        self.state.selecting.get_untracked()
    }

    pub(in crate::pages::terminal) fn is_copy_pending(&self) -> bool {
        self.state.pending_write_generation.with(Option::is_some)
    }

    pub(in crate::pages::terminal) fn can_begin_selection(&self) -> bool {
        self.state
            .terminal_session_state
            .mounted_capabilities
            .with(Option::is_some)
    }

    pub(in crate::pages::terminal) fn begin_selection(&self) -> bool {
        let ready = self
            .state
            .terminal_session_state
            .mounted_capabilities
            .with_untracked(|mounted| {
                let Some(capabilities) = mounted.as_ref() else {
                    return false;
                };
                (capabilities.clear_selection)();
                true
            });
        if ready {
            self.state.selecting.set(true);
        }
        ready
    }

    pub(in crate::pages::terminal) fn copy_selection(&self) {
        let Some(text) = self
            .state
            .terminal_session_state
            .mounted_capabilities
            .with_untracked(|mounted| {
                mounted
                    .as_ref()
                    .map(|capabilities| (capabilities.selection_text)())
            })
        else {
            return;
        };
        if text.is_empty() {
            self.state.toasts.warning("Select terminal text first");
            return;
        }
        let Some(generation) = self.state.begin_write() else {
            return;
        };
        let request = match request_clipboard_write(&text) {
            Ok(request) => request,
            Err(error) => {
                self.state.clear_current_write(generation);
                self.report_clipboard_error(error);
                return;
            }
        };
        self.spawn_clipboard_write(request, generation);
    }

    pub(in crate::pages::terminal) fn cancel_selection(&self) {
        self.state.finish_selection();
    }

    pub(in crate::pages::terminal) fn pointer_down<F>(
        &self,
        host: &web_sys::HtmlElement,
        event: &web_sys::PointerEvent,
        cell: F,
    ) where
        F: FnOnce() -> TerminalGridCell,
    {
        if !self.is_selecting_untracked() {
            return;
        }
        event.prevent_default();
        if !self.state.drag.borrow().is_idle() {
            return;
        }
        let endpoints = self
            .state
            .drag
            .borrow_mut()
            .begin(event.pointer_id(), cell())
            .expect("an idle selection drag accepts its first pointer");
        self.state.select(endpoints);
        self.state.captured_host.replace(Some(host.clone()));
        let _ = host.set_pointer_capture(event.pointer_id());
    }

    pub(in crate::pages::terminal) fn pointer_move<F>(&self, event: &web_sys::PointerEvent, cell: F)
    where
        F: FnOnce() -> TerminalGridCell,
    {
        if !self.is_selecting_untracked()
            || !self.state.drag.borrow().owns_pointer(event.pointer_id())
        {
            return;
        }
        event.prevent_default();
        let endpoints = self
            .state
            .drag
            .borrow_mut()
            .update(event.pointer_id(), cell())
            .expect("the active selection pointer can update its drag");
        self.state.select(endpoints);
    }

    pub(in crate::pages::terminal) fn pointer_up<F>(&self, event: &web_sys::PointerEvent, cell: F)
    where
        F: FnOnce() -> TerminalGridCell,
    {
        if !self.is_selecting_untracked()
            || !self.state.drag.borrow().owns_pointer(event.pointer_id())
        {
            return;
        }
        event.prevent_default();
        let endpoints = self
            .state
            .drag
            .borrow_mut()
            .finish(event.pointer_id(), cell())
            .expect("the active selection pointer can finish its drag");
        self.state.select(endpoints);
        self.state.release_pointer(event.pointer_id());
    }

    pub(in crate::pages::terminal) fn pointer_cancel(&self, event: &web_sys::PointerEvent) {
        if !self.is_selecting_untracked()
            || self
                .state
                .drag
                .borrow_mut()
                .cancel(event.pointer_id())
                .is_none()
        {
            return;
        }
        event.prevent_default();
        self.state.release_pointer(event.pointer_id());
    }

    pub(in crate::pages::terminal) fn pointer_capture_lost(&self, event: &web_sys::PointerEvent) {
        if self
            .state
            .drag
            .borrow_mut()
            .cancel(event.pointer_id())
            .is_some()
        {
            self.state.captured_host.borrow_mut().take();
        }
    }

    fn spawn_clipboard_write(&self, request: ClipboardWriteRequest, generation: u64) {
        let interaction = self.clone();
        spawn_local(async move {
            let request = request.resolve();
            let timeout = TimeoutFuture::new(CLIPBOARD_WRITE_TIMEOUT_MS);
            futures_util::pin_mut!(request);
            futures_util::pin_mut!(timeout);
            match select(request, timeout).await {
                Either::Left((result, _)) => {
                    interaction.finish_clipboard_write(generation, result);
                }
                Either::Right(((), _)) => interaction.handle_clipboard_write_timeout(generation),
            }
        });
    }

    fn finish_clipboard_write(&self, generation: u64, result: Result<(), ClipboardWriteError>) {
        if !self.state.write_is_current(generation) {
            return;
        }
        match result {
            Ok(()) => {
                self.state.finish_selection();
                self.state.toasts.success("Terminal selection copied");
            }
            Err(error) => {
                self.state.clear_current_write(generation);
                self.report_clipboard_error(error);
            }
        }
    }

    fn handle_clipboard_write_timeout(&self, generation: u64) {
        if !self.state.clear_current_write(generation) {
            return;
        }
        self.state.toasts.warning("Clipboard write timed out");
    }

    fn report_clipboard_error(&self, error: ClipboardWriteError) {
        match error {
            ClipboardWriteError::Unsupported => self
                .state
                .toasts
                .warning("Clipboard copy is unavailable in this browser"),
            ClipboardWriteError::Rejected => {
                self.state.toasts.warning("Clipboard access was denied");
            }
        }
    }

    fn dispose(&self) {
        if !self.state.alive.replace(false) {
            return;
        }
        self.state.pending_write_generation.set(None);
        self.state.reset_drag();
        self.state.selecting.set(false);
    }
}
