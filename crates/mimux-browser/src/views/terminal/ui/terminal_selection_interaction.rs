use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use futures_util::future::{Either, select};
use gloo_timers::future::TimeoutFuture;
use leptos::{prelude::*, task::spawn_local};
use leptos_i18n::td_string;
use mimux_i18n::Locale;
use send_wrapper::SendWrapper;

use super::super::{
    terminal_model::terminal_selection::{
        TerminalGridCell, TerminalSelectionDrag, TerminalSelectionEndpoints,
    },
    terminal_runtime::terminal_clipboard::{
        ClipboardWriteError, ClipboardWriteRequest, request_clipboard_write,
    },
    terminal_state::TerminalSessionsContext,
};
use crate::shared::toast::toast_context::ToastContext;

const CLIPBOARD_WRITE_TIMEOUT_MS: u32 = 5_000;

struct TerminalSelectionInteractionState {
    selecting: RwSignal<bool>,
    pending_write_generation: RwSignal<Option<u64>>,
    next_write_generation: Cell<u64>,
    drag: RefCell<TerminalSelectionDrag>,
    captured_host: RefCell<Option<web_sys::HtmlElement>>,
    alive: Cell<bool>,
    terminal_sessions_ctx: TerminalSessionsContext,
    toasts: ToastContext,
    locale: Locale,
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
        self.terminal_sessions_ctx
            .with_active_capabilities_untracked(|capabilities| {
                (capabilities.select)(endpoints.anchor, endpoints.focus);
            });
    }

    fn clear_renderer_selection(&self) {
        self.terminal_sessions_ctx
            .with_active_capabilities_untracked(|capabilities| {
                (capabilities.clear_selection)();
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
pub(in crate::views::terminal) struct TerminalSelectionInteraction {
    state: SendWrapper<Rc<TerminalSelectionInteractionState>>,
}

impl TerminalSelectionInteraction {
    pub(in crate::views::terminal) fn new(
        terminal_sessions_ctx: TerminalSessionsContext,
        toasts: ToastContext,
        locale: Locale,
    ) -> Self {
        let state = Rc::new(TerminalSelectionInteractionState {
            selecting: RwSignal::new(false),
            pending_write_generation: RwSignal::new(None),
            next_write_generation: Cell::new(0),
            drag: RefCell::new(TerminalSelectionDrag::default()),
            captured_host: RefCell::new(None),
            alive: Cell::new(true),
            terminal_sessions_ctx,
            toasts,
            locale,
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

    pub(in crate::views::terminal) fn is_selecting(&self) -> bool {
        self.state.selecting.get()
    }

    pub(in crate::views::terminal) fn is_selecting_untracked(&self) -> bool {
        self.state.selecting.get_untracked()
    }

    pub(in crate::views::terminal) fn is_copy_pending(&self) -> bool {
        self.state.pending_write_generation.with(Option::is_some)
    }

    pub(in crate::views::terminal) fn can_begin_selection(&self) -> bool {
        self.state.terminal_sessions_ctx.has_active_capabilities()
    }

    pub(in crate::views::terminal) fn begin_selection(&self) -> bool {
        let ready = self
            .state
            .terminal_sessions_ctx
            .try_with_active_capabilities_untracked(|capabilities| {
                (capabilities.clear_selection)();
            });
        if ready {
            self.state.selecting.set(true);
        }
        ready
    }

    pub(in crate::views::terminal) fn copy_selection(&self) {
        let Some(text) = self
            .state
            .terminal_sessions_ctx
            .map_active_capabilities_untracked(|capabilities| (capabilities.selection_text)())
        else {
            return;
        };
        if text.is_empty() {
            self.state.toasts.warning(td_string!(
                self.state.locale,
                terminal_selection.select_first
            ));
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

    pub(in crate::views::terminal) fn cancel_selection(&self) {
        self.state.finish_selection();
    }

    /// Resets pointer and copy interaction while preserving xterm's visible selection.
    pub(in crate::views::terminal) fn suspend(&self) {
        self.state.pending_write_generation.set(None);
        self.state.reset_drag();
        self.state.selecting.set(false);
    }

    pub(in crate::views::terminal) fn pointer_down<F>(
        &self,
        host: &web_sys::HtmlElement,
        event: &web_sys::PointerEvent,
        cell: F,
    ) where
        F: FnOnce() -> TerminalGridCell,
    {
        if self.begin_pointer_drag(host, event.pointer_id(), cell()) {
            event.prevent_default();
        }
    }

    pub(in crate::views::terminal) fn pointer_move<F>(&self, event: &web_sys::PointerEvent, cell: F)
    where
        F: FnOnce() -> TerminalGridCell,
    {
        if self.update_pointer_drag(event.pointer_id(), cell()) {
            event.prevent_default();
        }
    }

    pub(in crate::views::terminal) fn pointer_up<F>(&self, event: &web_sys::PointerEvent, cell: F)
    where
        F: FnOnce() -> TerminalGridCell,
    {
        if self.finish_pointer_drag(event.pointer_id(), cell()) {
            event.prevent_default();
        }
    }

    pub(in crate::views::terminal) fn pointer_cancel(&self, event: &web_sys::PointerEvent) {
        if self.cancel_pointer_drag(event.pointer_id()) {
            event.prevent_default();
        }
    }

    pub(in crate::views::terminal) fn pointer_capture_lost(&self, event: &web_sys::PointerEvent) {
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

    pub(in crate::views::terminal) fn begin_pointer_drag(
        &self,
        host: &web_sys::HtmlElement,
        pointer_id: i32,
        anchor: TerminalGridCell,
    ) -> bool {
        if !self.is_selecting_untracked() || !self.state.drag.borrow().is_idle() {
            return false;
        }
        let Some(endpoints) = self.state.drag.borrow_mut().begin(pointer_id, anchor) else {
            return false;
        };
        self.state.select(endpoints);
        self.state.captured_host.replace(Some(host.clone()));
        let _ = host.set_pointer_capture(pointer_id);
        true
    }

    pub(in crate::views::terminal) fn update_pointer_drag(
        &self,
        pointer_id: i32,
        focus: TerminalGridCell,
    ) -> bool {
        if !self.is_selecting_untracked() || !self.state.drag.borrow().owns_pointer(pointer_id) {
            return false;
        }
        let Some(endpoints) = self.state.drag.borrow_mut().update(pointer_id, focus) else {
            return false;
        };
        self.state.select(endpoints);
        true
    }

    pub(in crate::views::terminal) fn finish_pointer_drag(
        &self,
        pointer_id: i32,
        focus: TerminalGridCell,
    ) -> bool {
        if !self.is_selecting_untracked() || !self.state.drag.borrow().owns_pointer(pointer_id) {
            return false;
        }
        let Some(endpoints) = self.state.drag.borrow_mut().finish(pointer_id, focus) else {
            return false;
        };
        self.state.select(endpoints);
        self.state.release_pointer(pointer_id);
        true
    }

    pub(in crate::views::terminal) fn cancel_pointer_drag(&self, pointer_id: i32) -> bool {
        if self.state.drag.borrow_mut().cancel(pointer_id).is_none() {
            return false;
        }
        self.state.release_pointer(pointer_id);
        true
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
                self.state
                    .toasts
                    .success(td_string!(self.state.locale, terminal_selection.copied));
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
        self.state.toasts.warning(td_string!(
            self.state.locale,
            terminal_clipboard.write_timed_out
        ));
    }

    fn report_clipboard_error(&self, error: ClipboardWriteError) {
        match error {
            ClipboardWriteError::Unsupported => self.state.toasts.warning(td_string!(
                self.state.locale,
                terminal_clipboard.copy_unavailable
            )),
            ClipboardWriteError::Rejected => {
                self.state.toasts.warning(td_string!(
                    self.state.locale,
                    terminal_clipboard.access_denied
                ));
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
