//! Browser lifecycle and input handling for one mounted terminal renderer.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use leptos::{prelude::*, task::spawn_local};
use leptos_use::{UseEventListenerOptions, use_event_listener_with_options};
use mimux_models::SessionName;
use mimux_ui_contracts::test_ids;
use send_wrapper::SendWrapper;

use super::{
    SessionGeneration, TerminalSessionState, TerminalSessionsContext,
    terminal_model::{CellRect, TerminalGridCell, point_to_cell},
    terminal_runtime::{
        TerminalRendererConfig, TerminalRendererTheme, TerminalRuntimeRegistration,
        await_terminal_font, mount_terminal_session,
    },
    ui::TerminalSelectionInteraction,
};
use crate::{
    entities::terminal_settings::{TerminalSettingsContext, colors_for},
    shared::toast::ToastContext,
};

type TerminalRendererTeardown = Box<dyn FnOnce()>;

#[derive(Clone)]
struct TerminalRendererMountLifecycle {
    alive: Rc<Cell<bool>>,
    teardown: Rc<RefCell<Option<TerminalRendererTeardown>>>,
}

impl TerminalRendererMountLifecycle {
    fn new() -> Self {
        Self {
            alive: Rc::new(Cell::new(true)),
            teardown: Rc::new(RefCell::new(None)),
        }
    }

    fn is_alive(&self) -> bool {
        self.alive.get()
    }

    fn install(&self, teardown: TerminalRendererTeardown) {
        if !self.is_alive() {
            teardown();
            return;
        }
        let previous = self.teardown.borrow_mut().replace(teardown);
        assert!(
            previous.is_none(),
            "terminal renderer teardown installed twice"
        );
    }

    fn dispose(&self) {
        if !self.alive.replace(false) {
            return;
        }
        if let Some(teardown) = self.teardown.borrow_mut().take() {
            teardown();
        }
    }
}

/// Mounts one xterm renderer and owns its browser events and teardown.
#[component]
pub(in crate::views::terminal) fn TerminalSessionRendererHost(
    session_name: SessionName,
    working_directory: Option<String>,
    generation: SessionGeneration,
    on_ended: Callback<()>,
    selection_interaction: TerminalSelectionInteraction,
) -> impl IntoView {
    let terminal_host = NodeRef::<leptos::html::Div>::new();
    let terminal_session_state = expect_context::<TerminalSessionState>();
    let terminal_sessions_ctx = expect_context::<TerminalSessionsContext>();
    synchronize_terminal_session_mount(
        terminal_host,
        session_name,
        working_directory,
        generation,
        on_ended,
    );

    let block_mouse_input = |event: web_sys::MouseEvent| {
        event.prevent_default();
        event.stop_propagation();
    };
    let capture = UseEventListenerOptions::default().capture(true);
    let _ = use_event_listener_with_options(
        terminal_host,
        leptos::ev::mousedown,
        block_mouse_input,
        capture,
    );
    let _ = use_event_listener_with_options(
        terminal_host,
        leptos::ev::contextmenu,
        block_mouse_input,
        capture,
    );
    let handle_pointer_down = {
        let selection_interaction = selection_interaction.clone();
        move |event: web_sys::PointerEvent| {
            let Some(host) = terminal_host.get_untracked() else {
                return;
            };
            selection_interaction.pointer_down(&host, &event, || {
                visible_pointer_cell(&event, &terminal_host, terminal_sessions_ctx)
            });
        }
    };
    let handle_pointer_move = {
        let selection_interaction = selection_interaction.clone();
        move |event: web_sys::PointerEvent| {
            selection_interaction.pointer_move(&event, || {
                visible_pointer_cell(&event, &terminal_host, terminal_sessions_ctx)
            });
        }
    };
    let handle_pointer_up = {
        let selection_interaction = selection_interaction.clone();
        move |event: web_sys::PointerEvent| {
            selection_interaction.pointer_up(&event, || {
                visible_pointer_cell(&event, &terminal_host, terminal_sessions_ctx)
            });
        }
    };
    let handle_pointer_cancel = {
        let selection_interaction = selection_interaction.clone();
        move |event: web_sys::PointerEvent| selection_interaction.pointer_cancel(&event)
    };
    let handle_pointer_capture_lost = move |event: web_sys::PointerEvent| {
        selection_interaction.pointer_capture_lost(&event);
    };

    view! {
        <div
            node_ref=terminal_host
            data-testid=test_ids::TERMINAL_HOST.value()
            data-terminal-active=move || {
                terminal_sessions_ctx.is_generation_active(generation).to_string()
            }
            class="order-2 flex-1 min-h-0 overflow-hidden touch-none"
            on:focusin=move |_| terminal_session_state.input_focused.set(true)
            on:focusout=move |_| terminal_session_state.input_focused.set(false)
            on:pointerdown=handle_pointer_down
            on:pointermove=handle_pointer_move
            on:pointerup=handle_pointer_up
            on:pointercancel=handle_pointer_cancel
            on:lostpointercapture=handle_pointer_capture_lost
        ></div>
    }
}

fn synchronize_terminal_session_mount(
    terminal_host: NodeRef<leptos::html::Div>,
    session_name: SessionName,
    working_directory: Option<String>,
    generation: SessionGeneration,
    on_ended: Callback<()>,
) {
    let terminal_settings = expect_context::<TerminalSettingsContext>();
    let terminal_sessions_ctx = expect_context::<TerminalSessionsContext>();
    let terminal_session_state = expect_context::<TerminalSessionState>();
    let toasts = expect_context::<ToastContext>();

    Effect::new(move |_| {
        let Some(host_element) = terminal_host.get() else {
            return;
        };

        // Settings are captured for this mount; persistent renderers retain them until remount.
        let settings = terminal_settings.settings.get_untracked();
        let theme = TerminalRendererTheme::from_palette(&colors_for(settings.terminal_theme()));
        let configuration = TerminalRendererConfig::new(theme, settings.font_size());
        let session_name = session_name.clone();
        let working_directory = working_directory.clone();
        let ended_handler = Rc::new(move || on_ended.run(())) as Rc<dyn Fn()>;
        let registration = TerminalRuntimeRegistration::new(
            terminal_sessions_ctx,
            terminal_session_state,
            generation,
            ended_handler,
        );
        let lifecycle = TerminalRendererMountLifecycle::new();

        on_cleanup({
            // SendWrapper satisfies cleanup bounds for values confined to the WASM thread.
            let lifecycle = SendWrapper::new(lifecycle.clone());
            move || lifecycle.dispose()
        });

        spawn_local(async move {
            await_terminal_font().await;
            if !lifecycle.is_alive() {
                return;
            }
            let teardown = match mount_terminal_session(
                &host_element,
                &configuration,
                &session_name,
                working_directory.as_deref(),
                registration,
            ) {
                Ok(teardown) => teardown,
                Err(error) => {
                    toasts.error(error.to_string());
                    return;
                }
            };
            lifecycle.install(teardown);
        });
    });
}

fn visible_pointer_cell(
    event: &web_sys::PointerEvent,
    terminal_host: &NodeRef<leptos::html::Div>,
    terminal_sessions_ctx: TerminalSessionsContext,
) -> TerminalGridCell {
    let (columns, rows) = current_dimensions(terminal_sessions_ctx);
    let (column, row) = point_to_cell(
        f64::from(event.client_x()),
        f64::from(event.client_y()),
        xterm_screen_rect(terminal_host),
        columns,
        rows,
    );
    TerminalGridCell {
        column: u32::from(column),
        row: u32::from(row),
    }
}

/// Returns the mounted xterm grid rectangle or a zero rectangle before mount.
fn xterm_screen_rect(terminal_host: &NodeRef<leptos::html::Div>) -> CellRect {
    let Some(host) = terminal_host.get_untracked() else {
        return zero_rect();
    };
    let Ok(Some(screen)) = host.query_selector(".xterm-screen") else {
        return zero_rect();
    };
    element_rect(&screen)
}

fn element_rect(element: &web_sys::Element) -> CellRect {
    let rect = element.get_bounding_client_rect();
    CellRect {
        left: rect.left(),
        top: rect.top(),
        width: rect.width(),
        height: rect.height(),
    }
}

const fn zero_rect() -> CellRect {
    CellRect {
        left: 0.0,
        top: 0.0,
        width: 0.0,
        height: 0.0,
    }
}

/// Returns the active grid size or `(1, 1)` before mount.
fn current_dimensions(terminal_sessions_ctx: TerminalSessionsContext) -> (u16, u16) {
    terminal_sessions_ctx
        .map_active_capabilities_untracked(|capabilities| (capabilities.dimensions)())
        .unwrap_or((1, 1))
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, rc::Rc};

    use super::TerminalRendererMountLifecycle;

    #[test]
    fn dispose_executes_teardown_once() {
        let lifecycle = TerminalRendererMountLifecycle::new();
        let teardown_count = Rc::new(Cell::new(0));
        let teardown_count_for_callback = Rc::clone(&teardown_count);
        lifecycle.install(Box::new(move || {
            teardown_count_for_callback.set(teardown_count_for_callback.get() + 1);
        }));

        lifecycle.dispose();
        assert_eq!(teardown_count.get(), 1);

        lifecycle.dispose();
        assert_eq!(teardown_count.get(), 1);
    }

    #[test]
    fn install_after_dispose_executes_teardown_once() {
        let lifecycle = TerminalRendererMountLifecycle::new();
        lifecycle.dispose();

        let teardown_count = Rc::new(Cell::new(0));
        let teardown_count_for_callback = Rc::clone(&teardown_count);
        lifecycle.install(Box::new(move || {
            teardown_count_for_callback.set(teardown_count_for_callback.get() + 1);
        }));
        assert_eq!(teardown_count.get(), 1);

        lifecycle.dispose();
        assert_eq!(teardown_count.get(), 1);
    }
}
